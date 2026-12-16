# Playing on a phone's hotspot

One phone can host a world for everyone on its Wi-Fi hotspot (or on the same Wi-Fi), and play in it at the
same time. It is vanilla's Open to LAN: the hosting phone is the server and a player, and with commands
allowed it is the world's operator.

## Hosting

1. Turn on the phone's Wi-Fi hotspot (or join the same Wi-Fi as the other players).
2. Open a singleplayer world, open the pause menu and choose **Open to LAN**.
3. Pick the game mode and **Allow Commands** (the host gets operator rights: `/op`, `/kick`, `/gamemode`,
   `/time`, ...), then **Start LAN World**.

Chat then shows vanilla's line with the port, and on phones a second line with the address players on the
hotspot join at, such as `192.168.43.1:51234`. Tap an address to copy it.

Keep the game open on the hosting phone: when the system suspends the app in the background or the screen
locks, the server stops answering too.

## Joining

Other players (phones or computers, Horizon or vanilla 26.3) open **Multiplayer**. The world shows up under
**Scanning for games on your local network** after a few seconds. If it doesn't, choose **Direct Connection**
and type the address from the host's chat.

## How it works

Vanilla announces a LAN world on multicast group `224.0.2.60:4445` out of the default route's interface. A
phone sharing its connection routes by default over mobile data, so the announcement never reached its
hotspot. Horizon sends the same announcement out of every local network interface (Wi-Fi, Ethernet, a
shared hotspot; never mobile data, VPN tunnels or container bridges), and also to each network's broadcast
address on port 4445, which vanilla's listener hears too and phones that filter multicast still deliver. A
listener lists one host and port once, so a player sees the world once. The code is
`crates/horizon-client/src/lan/discovery.rs`.

On Android, Wi-Fi drops multicast packets unless an app holds a `WifiManager.MulticastLock`. The app takes one
at start (`crates/horizon-android/src/multicast.rs`, with the manifest's `CHANGE_WIFI_MULTICAST_STATE`) and holds
it while it runs, so the multiplayer screen hears announcements.

The join address hint is a Horizon extra (`horizon-extras`) and shows only on Android and iOS, where there is
no vanilla look to keep (`game/network/lan/publish_message.rs`).

On iOS, hearing LAN announcements needs Apple's multicast networking entitlement; without it, join by
address.
