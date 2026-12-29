//! DNS servers per network adapter (the System tab).
//!
//! Windows gets DNS servers from the network (usually the router) unless an adapter has its
//! own. Sift reads which it is, and can set an adapter's own servers, for IPv4 and IPv6, or
//! clear them so the network's are used again (`SetInterfaceDnsSettings`, as Settings
//! does). Each change is recorded with the servers it replaced. Sift itself never contacts
//! a DNS server: Windows does, for every app.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};

use crate::changes::Change;
use crate::error::{AppError, AppResult};

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub v4: [&'static str; 2],
    pub v6: [&'static str; 2],
}

/// Public DNS services, with the addresses each one publishes.
pub const PRESETS: [Preset; 6] = [
    Preset {
        id: "cloudflare",
        name: "Cloudflare",
        description: "A fast public DNS service. No filtering.",
        v4: ["1.1.1.1", "1.0.0.1"],
        v6: ["2606:4700:4700::1111", "2606:4700:4700::1001"],
    },
    Preset {
        id: "cloudflare-malware",
        name: "Cloudflare, blocks malware",
        description: "Cloudflare's service with known malware sites blocked.",
        v4: ["1.1.1.2", "1.0.0.2"],
        v6: ["2606:4700:4700::1112", "2606:4700:4700::1002"],
    },
    Preset {
        id: "google",
        name: "Google",
        description: "Google's public DNS service. No filtering.",
        v4: ["8.8.8.8", "8.8.4.4"],
        v6: ["2001:4860:4860::8888", "2001:4860:4860::8844"],
    },
    Preset {
        id: "quad9",
        name: "Quad9",
        description: "A non-profit DNS service that blocks known malicious sites.",
        v4: ["9.9.9.9", "149.112.112.112"],
        v6: ["2620:fe::fe", "2620:fe::9"],
    },
    Preset {
        id: "opendns",
        name: "OpenDNS",
        description: "Cisco's public DNS service.",
        v4: ["208.67.222.222", "208.67.220.220"],
        v6: ["2620:119:35::35", "2620:119:53::53"],
    },
    Preset {
        id: "adguard",
        name: "AdGuard",
        description: "Blocks ads and trackers for every app. Some sites may not work.",
        v4: ["94.140.14.14", "94.140.15.15"],
        v6: ["2a10:50c0::ad1:ff", "2a10:50c0::ad2:ff"],
    },
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub servers: Vec<&'static str>,
}

pub fn presets() -> Vec<PresetInfo> {
    PRESETS
        .iter()
        .map(|p| PresetInfo { id: p.id, name: p.name, description: p.description, servers: p.v4.iter().chain(&p.v6).copied().collect() })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Adapter {
    /// The adapter's GUID with braces, as in the registry.
    pub id: String,
    /// The name shown in Network Connections, e.g. "Wi-Fi".
    pub name: String,
    pub device: String,
    pub connected: bool,
    /// The servers Windows uses for it now, wherever they come from.
    pub in_use: Vec<String>,
    /// The adapter's own servers; empty means it uses the network's.
    pub own: Vec<String>,
    /// "automatic", a preset's id, or "custom".
    pub choice: &'static str,
}

/// What to set an adapter to.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DnsChoice {
    /// Use the network's servers.
    Automatic,
    Preset { id: String },
    Custom { servers: Vec<String> },
}

/// Servers in order, by address family.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Servers {
    pub v4: Vec<Ipv4Addr>,
    pub v6: Vec<Ipv6Addr>,
}

/// Split a stored server list. Windows accepts commas and spaces.
fn split(list: &str) -> impl Iterator<Item = &str> {
    list.split([',', ' ', ';']).filter(|s| !s.is_empty())
}

/// Do two stored lists name the same servers in the same order?
pub fn same(a: &str, b: &str) -> bool {
    let parse = |s: &str| split(s).map(|x| x.parse::<IpAddr>().map_err(|_| x.to_string())).collect::<Vec<_>>();
    parse(a) == parse(b)
}

/// Check what was typed in: up to four addresses of each family that can be a DNS server.
pub fn parse_servers(list: &[String]) -> AppResult<Servers> {
    let mut out = Servers::default();
    for text in list.iter().flat_map(|s| split(s)) {
        let bad = |why: &str| AppError::InvalidInput(format!("{text} {why}"));
        match text.parse::<IpAddr>().map_err(|_| bad("isn't an IP address. Enter addresses such as 1.1.1.1."))? {
            ip if ip.is_unspecified() || ip.is_multicast() => return Err(bad("can't be a DNS server's address.")),
            IpAddr::V4(ip) if ip.is_broadcast() => return Err(bad("can't be a DNS server's address.")),
            IpAddr::V4(ip) if !out.v4.contains(&ip) => out.v4.push(ip),
            IpAddr::V6(ip) if !out.v6.contains(&ip) => out.v6.push(ip),
            _ => {}
        }
    }
    if out.v4.is_empty() && out.v6.is_empty() {
        return Err(AppError::InvalidInput("Enter at least one DNS server address.".into()));
    }
    if out.v4.len() > 4 || out.v6.len() > 4 {
        return Err(AppError::InvalidInput("Enter up to four IPv4 and four IPv6 addresses.".into()));
    }
    Ok(out)
}

fn preset_servers(p: &Preset) -> Servers {
    Servers { v4: p.v4.iter().filter_map(|s| s.parse().ok()).collect(), v6: p.v6.iter().filter_map(|s| s.parse().ok()).collect() }
}

pub fn resolve(choice: &DnsChoice) -> AppResult<Servers> {
    match choice {
        DnsChoice::Automatic => Ok(Servers::default()),
        DnsChoice::Preset { id } => PRESETS
            .iter()
            .find(|p| p.id == id)
            .map(preset_servers)
            .ok_or_else(|| AppError::InvalidInput(format!("There's no DNS service called {id}."))),
        DnsChoice::Custom { servers } => parse_servers(servers),
    }
}

/// Which choice an adapter's own servers are. A preset still counts when only its IPv4 (or
/// only its IPv6) addresses are set.
pub fn choice_of(v4: &str, v6: &str) -> &'static str {
    if v4.is_empty() && v6.is_empty() {
        return "automatic";
    }
    PRESETS
        .iter()
        .find(|p| (v4.is_empty() || same(v4, &p.v4.join(","))) && (v6.is_empty() || same(v6, &p.v6.join(","))))
        .map_or("custom", |p| p.id)
}

fn joined(list: &[impl ToString]) -> String {
    list.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(",")
}

/// Windows' own helper adapters (Wi-Fi Direct, for example) have a `*` in their name, and
/// Network Connections hides them. They are listed only while connected.
fn hidden(name: &str, connected: bool) -> bool {
    !connected && name.contains('*')
}

/// Is this an adapter id as Windows writes it? It becomes part of a registry path.
fn valid_id(id: &str) -> bool {
    id.strip_prefix('{').and_then(|s| s.strip_suffix('}')).is_some_and(|s| crate::power::parse_guid(s).is_some())
}

#[cfg(windows)]
mod win {
    use std::ptr::null;

    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        DNS_INTERFACE_SETTINGS, DNS_INTERFACE_SETTINGS_VERSION1, DNS_SETTING_IPV6, DNS_SETTING_NAMESERVER,
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST, GetAdaptersAddresses, IF_TYPE_ETHERNET_CSMACD,
        IF_TYPE_IEEE80211, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::core::GUID;

    use super::*;
    use crate::winreg::{Hive, Key, View, wide};

    unsafe fn read_wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: the caller passes a NUL-terminated string.
        unsafe {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
        }
    }

    unsafe fn address(a: &SOCKET_ADDRESS) -> Option<IpAddr> {
        if a.lpSockaddr.is_null() {
            return None;
        }
        // SAFETY: the caller passes an address Windows filled in; its family says its type.
        unsafe {
            match (*a.lpSockaddr).sa_family {
                AF_INET => Some(IpAddr::V4(Ipv4Addr::from((*a.lpSockaddr.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()))),
                AF_INET6 => Some(IpAddr::V6(Ipv6Addr::from((*a.lpSockaddr.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte))),
                _ => None,
            }
        }
    }

    /// The adapter's own servers as stored, or "" when it uses the network's.
    pub fn own_servers(id: &str, v6: bool) -> String {
        let family = if v6 { "Tcpip6" } else { "Tcpip" };
        if !valid_id(id) {
            return String::new();
        }
        Key::open(Hive::LocalMachine, &format!(r"SYSTEM\CurrentControlSet\Services\{family}\Parameters\Interfaces\{id}"), View::Native)
            .and_then(|k| k.string("NameServer"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    /// Ethernet and Wi-Fi adapters, including virtual ones; connected ones first.
    pub fn list() -> AppResult<Vec<Adapter>> {
        let flags = GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
        let mut size = 32 * 1024u32;
        // u64s, so the structures are aligned.
        let mut buf: Vec<u64>;
        let mut tries = 0;
        loop {
            buf = vec![0u64; (size as usize).div_ceil(8)];
            // SAFETY: the buffer is valid for `size` bytes.
            let rc = unsafe { GetAdaptersAddresses(AF_UNSPEC as u32, flags, null(), buf.as_mut_ptr().cast(), &mut size) };
            tries += 1;
            match rc {
                ERROR_SUCCESS => break,
                ERROR_NO_DATA => return Ok(Vec::new()),
                // The list grew in between: try again with the size Windows asked for.
                ERROR_BUFFER_OVERFLOW if tries < 5 => {}
                code => return Err(AppError::Internal(format!("Windows couldn't list the network adapters (error {code})."))),
            }
        }
        let mut out = Vec::new();
        let mut next: *const IP_ADAPTER_ADDRESSES_LH = buf.as_ptr().cast();
        while !next.is_null() {
            // SAFETY: Windows filled the buffer with a linked list that stays valid while `buf` does.
            let a = unsafe { &*next };
            next = a.Next;
            if a.IfType != IF_TYPE_ETHERNET_CSMACD && a.IfType != IF_TYPE_IEEE80211 {
                continue;
            }
            // SAFETY: as above; the strings and addresses point into the buffer.
            let (id, name, device, in_use) = unsafe {
                let mut in_use = Vec::new();
                let mut d = a.FirstDnsServerAddress;
                while !d.is_null() {
                    in_use.extend(address(&(*d).Address).map(|ip| ip.to_string()));
                    d = (*d).Next;
                }
                let id = std::ffi::CStr::from_ptr(a.AdapterName.cast()).to_string_lossy().into_owned();
                (id, read_wide(a.FriendlyName), read_wide(a.Description), in_use)
            };
            let connected = a.OperStatus == IfOperStatusUp;
            if hidden(&name, connected) {
                continue;
            }
            let (v4, v6) = (own_servers(&id, false), own_servers(&id, true));
            out.push(Adapter {
                choice: choice_of(&v4, &v6),
                own: split(&v4).chain(split(&v6)).map(str::to_string).collect(),
                id,
                name,
                device,
                connected,
                in_use,
            });
        }
        out.sort_by(|x, y| y.connected.cmp(&x.connected).then_with(|| x.name.to_lowercase().cmp(&y.name.to_lowercase())));
        Ok(out)
    }

    type SetDns = unsafe extern "system" fn(GUID, *const DNS_INTERFACE_SETTINGS) -> u32;

    /// Looked up when needed: Windows 10 before version 2004 doesn't have it, and linking to
    /// it would stop Sift from starting there.
    fn set_dns_function() -> Option<SetDns> {
        // SAFETY: iphlpapi.dll is loaded (GetAdaptersAddresses comes from it); the function
        // has had this signature since it was added.
        unsafe {
            let module = GetModuleHandleW(wide("iphlpapi.dll").as_ptr());
            if module.is_null() {
                return None;
            }
            GetProcAddress(module, c"SetInterfaceDnsSettings".as_ptr().cast()).map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, SetDns>(f))
        }
    }

    /// Set one family's servers; "" goes back to the network's.
    pub fn write(id: &str, v6: bool, servers: &str) -> AppResult<()> {
        let guid = Some(id)
            .filter(|id| valid_id(id))
            .and_then(|id| crate::power::parse_guid(&id[1..id.len() - 1]))
            .ok_or_else(|| AppError::InvalidInput("That network adapter isn't on this PC.".into()))?;
        let set = set_dns_function().ok_or_else(|| AppError::InvalidInput("Changing DNS servers needs Windows 10 version 2004 or later.".into()))?;
        let mut text = wide(servers);
        let settings = DNS_INTERFACE_SETTINGS {
            Version: DNS_INTERFACE_SETTINGS_VERSION1,
            Flags: (DNS_SETTING_NAMESERVER | if v6 { DNS_SETTING_IPV6 } else { 0 }) as u64,
            NameServer: text.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: the settings and the text they point to outlive the call.
        match unsafe { set(GUID::from_u128(guid), &settings) } {
            ERROR_SUCCESS => Ok(()),
            ERROR_ACCESS_DENIED if !crate::platform::is_elevated() => Err(AppError::NeedsAdmin(
                "Windows only lets an administrator change DNS servers. Sift isn't running as administrator.".into(),
            )),
            // ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND
            2 | 1168 => Err(AppError::InvalidInput("That network adapter isn't on this PC anymore.".into())),
            code => Err(AppError::Internal(format!("Windows didn't accept the DNS servers (error {code})."))),
        }
    }

    /// Set an adapter's DNS servers. Returns the adapter's name and the changes made. If one
    /// family fails, the other is put back.
    pub fn set(id: &str, choice: &DnsChoice) -> AppResult<(String, Vec<Change>)> {
        let want = resolve(choice)?;
        let adapter = list()?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| AppError::InvalidInput("That network adapter isn't on this PC anymore.".into()))?;
        let mut made: Vec<Change> = Vec::new();
        for (v6, servers) in [(false, joined(&want.v4)), (true, joined(&want.v6))] {
            let before = own_servers(id, v6);
            if same(&before, &servers) {
                continue;
            }
            if let Err(e) = write(id, v6, &servers) {
                for change in made.iter().rev() {
                    if let Change::Dns { v6, before, .. } = change
                        && let Err(e) = write(id, *v6, before)
                    {
                        tracing::warn!(error = %e, "could not put the DNS servers back");
                    }
                }
                return Err(e);
            }
            made.push(Change::Dns { adapter: id.to_string(), name: adapter.name.clone(), v6, before, after: own_servers(id, v6) });
        }
        tracing::info!(adapter = adapter.name, changes = made.len(), "DNS servers set");
        Ok((adapter.name, made))
    }
}

#[cfg(windows)]
pub use win::{list, own_servers, set, write};

#[cfg(not(windows))]
pub fn list() -> AppResult<Vec<Adapter>> {
    Ok(Vec::new())
}

#[cfg(not(windows))]
pub fn set(_: &str, choice: &DnsChoice) -> AppResult<(String, Vec<Change>)> {
    resolve(choice)?;
    Err(AppError::InvalidInput("DNS servers can only be changed on Windows.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> AppResult<Servers> {
        parse_servers(&[text.to_string()])
    }

    #[test]
    fn typed_addresses() {
        let s = parse("1.1.1.1, 1.0.0.1  2606:4700:4700::1111 1.1.1.1").unwrap();
        assert_eq!((joined(&s.v4), joined(&s.v6)), ("1.1.1.1,1.0.0.1".into(), "2606:4700:4700::1111".into()));
        // A resolver on this PC is fine.
        assert!(parse("127.0.0.1").is_ok());
        for bad in ["", " , ", "1.1.1", "dns.google", "0.0.0.0", "::", "224.0.0.1", "255.255.255.255", "1.1.1.1:53", "1.1.1.1 2.2.2.2 3.3.3.3 4.4.4.4 5.5.5.5"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn preset_addresses_are_valid_and_recognised() {
        for p in &PRESETS {
            let s = preset_servers(p);
            assert_eq!((s.v4.len(), s.v6.len()), (2, 2), "{}", p.id);
            assert_eq!(choice_of(&joined(&s.v4), &joined(&s.v6)), p.id);
            assert_eq!(choice_of(&p.v4.join(" "), ""), p.id);
        }
        assert_eq!(choice_of("", ""), "automatic");
        assert_eq!(choice_of("192.168.1.1", ""), "custom");
        // One service for IPv4 and another for IPv6.
        assert_eq!(choice_of("1.1.1.1,1.0.0.1", "2620:fe::fe,2620:fe::9"), "custom");
        assert!(resolve(&DnsChoice::Preset { id: "nope".into() }).is_err());
    }

    #[test]
    fn compares_stored_lists() {
        assert!(same("1.1.1.1,1.0.0.1", "1.1.1.1 1.0.0.1"));
        assert!(same("2620:FE::FE", "2620:fe:0::fe"));
        assert!(!same("1.1.1.1,1.0.0.1", "1.0.0.1,1.1.1.1"));
        assert!(!same("", "1.1.1.1"));
    }

    #[test]
    fn adapter_ids() {
        assert!(valid_id("{8C5E7FDA-E8BF-4A96-9A85-A6E23A8C635C}"));
        assert!(!valid_id(r"{8C5E7FDA-E8BF-4A96-9A85-A6E23A8C635C}\..\x"));
        assert!(!valid_id("8C5E7FDA-E8BF-4A96-9A85-A6E23A8C635C"));
        assert!(hidden("Local Area Connection* 9", false));
        assert!(!hidden("Local Area Connection* 9", true) && !hidden("Ethernet", false));
    }

    /// What Sift reads on this PC: cargo test dns::tests::this_pc -- --ignored --nocapture
    #[cfg(windows)]
    #[test]
    #[ignore = "prints this PC's network adapters"]
    fn this_pc() {
        for a in list().unwrap() {
            println!("{a:#?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn lists_adapters() {
        for a in list().unwrap() {
            assert!(valid_id(&a.id), "{a:?}");
            assert!(!a.name.is_empty());
        }
        assert!(set("{00000000-0000-0000-0000-000000000000}", &DnsChoice::Automatic).is_err());
    }
}
