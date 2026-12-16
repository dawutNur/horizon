//! LAN game discovery: LanServerPinger announces a hosted world on the
//! multicast group 224.0.2.60:4445 every 1.5 seconds as
//! `[MOTD]text[/MOTD][AD]port[/AD]`, and LanServerDetection collects those
//! announcements for the multiplayer screen.
//!
//! Vanilla sends the announcement once, out of the default route's interface.
//! A phone sharing its connection as a Wi-Fi hotspot routes by default over
//! mobile data, so the players on its hotspot would never hear it. Here each
//! announcement goes to the same group on every [local network](local_networks),
//! and also to that network's broadcast address on the same port, which a
//! vanilla listener (bound to the port on every address) hears as well and
//! phones that filter multicast still deliver. The text is vanilla's, and a
//! listener lists one host and port once, so nothing else changes.
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};

pub const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 2, 60);
pub const PORT: u16 = 4445;
/// LanServerPinger sleeps 1500 ms between announcements.
const INTERVAL: Duration = Duration::from_millis(1500);

/// LanServerPinger.createPingString.
pub fn ping_string(motd: &str, port: u16) -> String {
    ping_string_text(motd, &port.to_string())
}
/// LanServerPinger.createPingString with the address as text.
pub fn ping_string_text(motd: &str, address: &str) -> String {
    format!("[MOTD]{motd}[/MOTD][AD]{address}[/AD]")
}
/// String.indexOf(needle, from) on a Rust string (byte offsets).
fn index_of(s: &str, needle: &str, from: usize) -> Option<usize> {
    s.get(from..)?.find(needle).map(|i| i + from)
}
/// LanServerPinger.parseMotd; "missing no" when there is none.
pub fn parse_motd(s: &str) -> String {
    let Some(start) = s.find("[MOTD]") else {
        return "missing no".to_owned();
    };
    match index_of(s, "[/MOTD]", start + "[MOTD]".len()) {
        Some(end) => s[start + "[MOTD]".len()..end].to_owned(),
        None => "missing no".to_owned(),
    }
}
/// LanServerPinger.parseAddress: the text between [AD] and [/AD] after the
/// only [/MOTD], as announced (vanilla does not check it is a port).
pub fn parse_address(s: &str) -> Option<String> {
    let end_motd = s.find("[/MOTD]")?;
    if index_of(s, "[/MOTD]", end_motd + "[/MOTD]".len()).is_some() {
        return None;
    }
    let start = index_of(s, "[AD]", end_motd + "[/MOTD]".len())?;
    let end = index_of(s, "[/AD]", start + "[AD]".len())?;
    Some(s[start + "[AD]".len()..end].to_owned())
}
/// The most games the list keeps: any host on the network can announce, and the
/// multiplayer screen copies the list every frame. Vanilla's list has no bound;
/// this one only matters past 64 distinct announcements.
pub const MAX_GAMES: usize = 64;
/// The port a LAN announcement's address names: ASCII digits that make a port
/// from 1 to 65535, or 25565 when it is empty. Anything else names none.
pub fn announced_port(address: &str) -> Option<u16> {
    if address.is_empty() {
        return Some(25565);
    }
    if !address.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    address.parse::<u16>().ok().filter(|&port| port != 0)
}
/// LanServerDetection.LanServerList.addServer: an announcement from `ip`.
/// A new address joins the list; a known one keeps its first MOTD. True
/// when the list changed. The listed address is `ip:address` as announced,
/// even when it is empty or no port, as vanilla lists it. Joining goes to `ip`
/// and the [`announced_port`] (an empty address joins on 25565), so a LAN
/// announcement never points a join at another host; one that names no port
/// has nowhere to join. A full list takes no more.
pub fn add_server(games: &mut Vec<LanGame>, ping: &str, ip: &str) -> bool {
    let motd = parse_motd(ping);
    let Some(address) = parse_address(ping) else {
        return false;
    };
    if games.len() >= MAX_GAMES {
        return false;
    }
    let join = ip
        .parse::<IpAddr>()
        .ok()
        .zip(announced_port(&address))
        .map(|(ip, port)| SocketAddr::new(ip, port));
    let address = format!("{ip}:{address}");
    if games.iter().any(|g| g.address == address) {
        return false;
    }
    games.push(LanGame {
        motd,
        address,
        join,
    });
    true
}

/// One IPv4 network this machine is on, where LAN games are announced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalNetwork {
    pub interface: String,
    pub ip: Ipv4Addr,
    /// The network's broadcast address, when it has one.
    pub broadcast: Option<Ipv4Addr>,
}

/// Interfaces that lead off the local network: mobile data (Android's
/// `rmnet`/`ccmni`, iOS's `pdp_ip`), its IPv6 translation (`clat`, `v4-`),
/// VPN tunnels, and containers and virtual machines nobody else reaches.
fn off_network_interface(name: &str) -> bool {
    [
        "rmnet",
        "rev_rmnet",
        "ccmni",
        "pdp",
        "clat",
        "v4-",
        "dummy",
        "tun",
        "utun",
        "ppp",
        "ipsec",
        "wg",
        "tailscale",
        "awdl",
        "llw",
        "docker",
        "br-",
        "veth",
        "virbr",
        "vboxnet",
        "vmnet",
        "lxc",
        "cni",
        "podman",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

/// The IPv4 networks other players can be on: Wi-Fi, Ethernet, and a hotspot
/// this machine shares (Android's `ap0`/`swlan0`/`wlan1`, iOS's `bridge100`).
/// No loopback, link-local or mobile-data address. Each address once, in the
/// system's order.
pub fn local_networks() -> Vec<LocalNetwork> {
    select_local_networks(
        if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| match i.addr {
                if_addrs::IfAddr::V4(v4) => Some((i.name, v4.ip, v4.broadcast)),
                if_addrs::IfAddr::V6(_) => None,
            }),
    )
}

fn select_local_networks(
    found: impl IntoIterator<Item = (String, Ipv4Addr, Option<Ipv4Addr>)>,
) -> Vec<LocalNetwork> {
    let mut networks: Vec<LocalNetwork> = Vec::new();
    for (interface, ip, broadcast) in found {
        if ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_multicast()
            || off_network_interface(&interface)
            || networks.iter().any(|n| n.ip == ip)
        {
            continue;
        }
        let broadcast = broadcast.filter(|b| !b.is_unspecified() && *b != ip);
        networks.push(LocalNetwork {
            interface,
            ip,
            broadcast,
        });
    }
    networks
}

/// Where one announcement goes: the group out of each network's interface
/// and each network's broadcast address. With no network found, the group
/// out of the default route, as vanilla sends it.
fn announcement_targets(networks: &[LocalNetwork]) -> Vec<(Option<Ipv4Addr>, SocketAddrV4)> {
    let group = SocketAddrV4::new(GROUP, PORT);
    if networks.is_empty() {
        return vec![(None, group)];
    }
    let mut targets = Vec::new();
    for network in networks {
        targets.push((Some(network.ip), group));
    }
    for network in networks {
        if let Some(broadcast) = network.broadcast {
            let target = SocketAddrV4::new(broadcast, PORT);
            if !targets.iter().any(|(_, t)| *t == target) {
                targets.push((None, target));
            }
        }
    }
    targets
}

/// Send one announcement to every [target](announcement_targets). A target
/// that fails (an interface going down) doesn't stop the others.
fn announce(socket: &socket2::Socket, message: &[u8]) {
    for (interface, target) in announcement_targets(&local_networks()) {
        if let Some(ip) = interface
            && socket.set_multicast_if_v4(&ip).is_err()
        {
            continue;
        }
        let _ = socket.send_to(message, &SocketAddr::V4(target).into());
    }
}

/// Announces one hosted world until dropped.
pub struct Pinger {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}
impl Pinger {
    pub fn start(motd: String, port: u16) -> io::Result<Self> {
        let socket = socket2::Socket::new(
            socket2::Domain::IPV4,
            socket2::Type::DGRAM,
            Some(socket2::Protocol::UDP),
        )?;
        socket.set_broadcast(true)?;
        socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let message = ping_string(&motd, port);
        let thread = std::thread::Builder::new()
            .name("horizon-lan-ping".into())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    announce(&socket, message.as_bytes());
                    let mut slept = Duration::ZERO;
                    while slept < INTERVAL && !flag.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(50));
                        slept += Duration::from_millis(50);
                    }
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}
impl Drop for Pinger {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A world announced on the local network.
#[derive(Clone, Debug, PartialEq)]
pub struct LanGame {
    pub motd: String,
    /// The address as vanilla lists it: the sender's IP, a colon and the
    /// announced text.
    pub address: String,
    /// Where joining it connects: the sender's IP and the announced port.
    /// None when the announcement names no port.
    pub join: Option<SocketAddr>,
}
/// The most characters of an address a LAN row shows.
const SHOWN_ADDRESS_CHARS: usize = 64;
impl LanGame {
    /// The address as its row shows it: control and bidirectional-control
    /// characters escaped as `\u{..}`, so announced text cannot reorder or
    /// break the row, and cut to [`SHOWN_ADDRESS_CHARS`] with an ellipsis.
    pub fn shown_address(&self) -> String {
        let mut shown = String::new();
        for (i, c) in self.address.chars().enumerate() {
            if i == SHOWN_ADDRESS_CHARS {
                shown.push('\u{2026}');
                break;
            }
            let bidi = matches!(
                c,
                '\u{061c}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            );
            if c.is_control() || bidi {
                shown += &format!("\\u{{{:x}}}", c as u32);
            } else {
                shown.push(c);
            }
        }
        shown
    }
}
type Games = Arc<Mutex<Vec<LanGame>>>;

/// Listens for announcements until the last clone is dropped.
#[derive(Clone, Debug)]
pub struct Scanner {
    inner: Arc<ScanInner>,
}
#[derive(Debug)]
struct ScanInner {
    games: Games,
    stop: Arc<AtomicBool>,
    /// How many games `take_found` has handed out.
    taken: Mutex<usize>,
}
impl Drop for ScanInner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl Scanner {
    /// Bind the discovery port; without it the list simply stays empty.
    pub fn start() -> Self {
        let games: Games = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        // Constructing multiplayer screens in unit tests must not open the LAN.
        if !cfg!(test)
            && !super::test_loopback()
            && let Ok(socket) = bind_listener()
        {
            let (games, stop) = (games.clone(), stop.clone());
            let _ = std::thread::Builder::new()
                .name("horizon-lan-scan".into())
                .spawn(move || listen(socket, games, stop));
        }
        Self {
            inner: Arc::new(ScanInner {
                games,
                stop,
                taken: Mutex::new(0),
            }),
        }
    }
    #[cfg(test)]
    pub(crate) fn for_tests(games: Vec<LanGame>) -> Self {
        Self {
            inner: Arc::new(ScanInner {
                games: Arc::new(Mutex::new(games)),
                stop: Arc::new(AtomicBool::new(false)),
                taken: Mutex::new(0),
            }),
        }
    }
    /// The worlds announced since the scan started, in order (vanilla's
    /// list keeps them while the multiplayer screen is open).
    pub fn games(&self) -> Vec<LanGame> {
        self.inner.games.lock().unwrap().clone()
    }
    /// `LanServerList.takeDirty` with `updateNetworkServers`' new count: the
    /// games found since the last call, with their place in [`games`](Self::games).
    pub fn take_found(&self) -> Vec<(usize, LanGame)> {
        let games = self.inner.games.lock().unwrap();
        let mut taken = self.inner.taken.lock().unwrap();
        let found = games.iter().cloned().enumerate().skip(*taken).collect();
        *taken = games.len();
        found
    }
}
fn bind_listener() -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(("0.0.0.0", PORT))?;
    socket.join_multicast_v4(&GROUP, &Ipv4Addr::UNSPECIFIED)?;
    // Also on every other local network, so a game announced on a hotspot is
    // heard while the default route is elsewhere. The default interface's
    // network is already joined, and joining it again fails: that is fine.
    for network in local_networks() {
        let _ = socket.join_multicast_v4(&GROUP, &network.ip);
    }
    socket.set_read_timeout(Some(Duration::from_millis(250)))?;
    Ok(socket)
}
fn listen(socket: UdpSocket, games: Games, stop: Arc<AtomicBool>) {
    let mut buf = [0u8; 1024];
    while !stop.load(Ordering::Relaxed) {
        let Ok((n, from)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let text = String::from_utf8_lossy(&buf[..n]);
        add_server(&mut games.lock().unwrap(), &text, &from.ip().to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `takeDirty`: each world found is handed out once, in order.
    #[test]
    fn found_worlds_are_taken_once() {
        let scanner = Scanner {
            inner: Arc::new(ScanInner {
                games: Arc::default(),
                stop: Arc::default(),
                taken: Mutex::new(0),
            }),
        };
        let found = |s: &Scanner| -> Vec<usize> { s.take_found().iter().map(|f| f.0).collect() };
        assert!(found(&scanner).is_empty());
        add_server(
            &mut scanner.inner.games.lock().unwrap(),
            &ping_string("A", 1),
            "10.0.0.2",
        );
        add_server(
            &mut scanner.inner.games.lock().unwrap(),
            &ping_string("B", 2),
            "10.0.0.3",
        );
        assert_eq!(found(&scanner), [0, 1]);
        assert!(found(&scanner).is_empty());
        add_server(
            &mut scanner.inner.games.lock().unwrap(),
            &ping_string("C", 3),
            "10.0.0.4",
        );
        assert_eq!(scanner.take_found()[0].1.motd, "C");
    }

    /// Announcements from one host or many cannot grow the list past [`MAX_GAMES`].
    #[test]
    fn the_list_is_bounded() {
        let mut games = Vec::new();
        for i in 0..MAX_GAMES {
            assert!(add_server(
                &mut games,
                &ping_string("A", 1000 + i as u16),
                "10.0.0.2"
            ));
        }
        assert!(!add_server(
            &mut games,
            &ping_string("A", 60000),
            "10.0.0.2"
        ));
        assert_eq!(games.len(), MAX_GAMES);
    }

    /// LanServerList.addServer lists an announced address that is empty or no
    /// port as `ip:address`, like any other (the lan parity harness hears these).
    #[test]
    fn an_address_that_is_no_port_is_listed_as_announced() {
        let mut games = Vec::new();
        for (address, ip) in [
            ("", "192.168.1.10"),
            ("x", "10.0.0.2"),
            ("25565", "10.0.0.2"),
        ] {
            assert!(add_server(&mut games, &ping_string_text("A", address), ip));
        }
        let listed: Vec<&str> = games.iter().map(|g| g.address.as_str()).collect();
        assert_eq!(listed, ["192.168.1.10:", "10.0.0.2:x", "10.0.0.2:25565"]);
        assert!(!add_server(
            &mut games,
            &ping_string_text("B", ""),
            "192.168.1.10"
        ));
    }

    /// Joining goes to the sender's IP and a plain port, never to a host the
    /// announced text names.
    #[test]
    fn joining_goes_to_the_sender_and_a_plain_port() {
        for (address, port) in [
            ("", Some(25565)),
            ("1", Some(1)),
            ("65535", Some(65535)),
            ("0080", Some(80)),
            ("0", None),
            ("65536", None),
            ("+80", None),
            ("-1", None),
            (" 80", None),
            ("x", None),
            ("80:evil.example", None),
            ("evil.example:80", None),
            ("1:2", None),
            ("\u{0661}", None),
        ] {
            assert_eq!(announced_port(address), port, "{address:?}");
            let mut games = Vec::new();
            assert!(add_server(
                &mut games,
                &ping_string_text("A", address),
                "10.0.0.2"
            ));
            let expected = port.map(|p| SocketAddr::from(([10, 0, 0, 2], p)));
            assert_eq!(games[0].join, expected, "{address:?}");
        }
        let mut games = Vec::new();
        assert!(add_server(&mut games, &ping_string("A", 25566), "fe80::1"));
        assert_eq!(games[0].address, "fe80::1:25566");
        assert_eq!(games[0].join.unwrap().to_string(), "[fe80::1]:25566");
    }

    /// The row shows control and bidi characters escaped and a long address
    /// cut; the listed address keeps them.
    #[test]
    fn the_shown_address_is_escaped_and_cut() {
        let game = |address: &str| LanGame {
            motd: String::new(),
            address: address.to_owned(),
            join: None,
        };
        assert_eq!(game("10.0.0.2:25565").shown_address(), "10.0.0.2:25565");
        assert_eq!(
            game("10.0.0.2:\u{202e}x\n\u{2066}").shown_address(),
            "10.0.0.2:\\u{202e}x\\u{a}\\u{2066}"
        );
        let long = format!("10.0.0.2:{}", "9".repeat(100));
        let shown = game(&long).shown_address();
        assert_eq!(shown.chars().count(), SHOWN_ADDRESS_CHARS + 1);
        assert!(shown.ends_with('\u{2026}'));
        assert!(long.starts_with(shown.trim_end_matches('\u{2026}')));
    }

    /// A hotspot phone: its hotspot and Wi-Fi are local networks, mobile data,
    /// its IPv6 translation, loopback and a VPN are not.
    #[test]
    fn local_networks_are_the_ones_players_share() {
        let ip = |a, b, c, d| Ipv4Addr::new(a, b, c, d);
        let found = [
            ("lo".to_owned(), ip(127, 0, 0, 1), None),
            ("rmnet_data0".to_owned(), ip(10, 41, 7, 3), None),
            ("v4-rmnet_data0".to_owned(), ip(192, 0, 0, 4), None),
            ("tun0".to_owned(), ip(10, 8, 0, 2), Some(ip(10, 8, 0, 255))),
            (
                "wlan0".to_owned(),
                ip(169, 254, 3, 9),
                Some(ip(169, 254, 255, 255)),
            ),
            (
                "ap0".to_owned(),
                ip(192, 168, 43, 1),
                Some(ip(192, 168, 43, 255)),
            ),
            (
                "wlan0".to_owned(),
                ip(192, 168, 1, 20),
                Some(ip(192, 168, 1, 255)),
            ),
            (
                "bridge100".to_owned(),
                ip(172, 20, 10, 1),
                Some(ip(0, 0, 0, 0)),
            ),
            (
                "ap0".to_owned(),
                ip(192, 168, 43, 1),
                Some(ip(192, 168, 43, 255)),
            ),
        ];
        let networks = select_local_networks(found);
        let listed: Vec<(&str, Ipv4Addr, Option<Ipv4Addr>)> = networks
            .iter()
            .map(|n| (n.interface.as_str(), n.ip, n.broadcast))
            .collect();
        assert_eq!(
            listed,
            [
                ("ap0", ip(192, 168, 43, 1), Some(ip(192, 168, 43, 255))),
                ("wlan0", ip(192, 168, 1, 20), Some(ip(192, 168, 1, 255))),
                ("bridge100", ip(172, 20, 10, 1), None),
            ]
        );
    }

    /// Each announcement goes to the group out of every local network and to
    /// each network's broadcast address; with none, to the group as vanilla.
    #[test]
    fn announcements_reach_every_local_network() {
        let group = SocketAddrV4::new(GROUP, PORT);
        assert_eq!(announcement_targets(&[]), [(None, group)]);
        let network = |ip: [u8; 4], broadcast: Option<[u8; 4]>| LocalNetwork {
            interface: String::new(),
            ip: ip.into(),
            broadcast: broadcast.map(Into::into),
        };
        let targets = announcement_targets(&[
            network([192, 168, 43, 1], Some([192, 168, 43, 255])),
            network([172, 20, 10, 1], None),
        ]);
        assert_eq!(
            targets,
            [
                (Some(Ipv4Addr::new(192, 168, 43, 1)), group),
                (Some(Ipv4Addr::new(172, 20, 10, 1)), group),
                (
                    None,
                    SocketAddrV4::new(Ipv4Addr::new(192, 168, 43, 255), PORT)
                ),
            ]
        );
    }

    #[test]
    fn ping_string_round_trips() {
        let s = ping_string("Steve - World", 25565);
        assert_eq!(s, "[MOTD]Steve - World[/MOTD][AD]25565[/AD]");
        assert_eq!(parse_motd(&s), "Steve - World");
        assert_eq!(parse_address(&s).as_deref(), Some("25565"));
        assert_eq!(parse_address("[AD]1[/AD]"), None);
        assert_eq!(parse_address("[/MOTD][AD]x[/AD][/MOTD]"), None);
        assert_eq!(parse_motd("junk"), "missing no");
        let mut games = Vec::new();
        assert!(add_server(&mut games, &s, "10.0.0.2"));
        assert!(!add_server(
            &mut games,
            &ping_string("Other", 25565),
            "10.0.0.2"
        ));
        assert_eq!(games[0].motd, "Steve - World");
    }
}
