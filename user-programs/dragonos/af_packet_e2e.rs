//! DragonOS, `af_packet_e2e.cc`: Ethernet frames sent and received on
//! `AF_PACKET` sockets: `sendto` and `sendmsg` with a gather list, `recvfrom`
//! and `recvmsg` with a scatter list and the `sockaddr_ll` that they fill in,
//! `SOCK_DGRAM` sockets for which the kernel builds the Ethernet header,
//! `PACKET_AUXDATA`, `MSG_PEEK`, the MTU with a VLAN tag, classic BPF filters,
//! the receive buffer size, and `PACKET_FANOUT`.
//! From `af_packet_e2e.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const IOCTL: usize = 16;
const GETPID: usize = 39;
const SOCKET: usize = 41;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const SENDMSG: usize = 46;
const RECVMSG: usize = 47;
const BIND: usize = 49;
const SETSOCKOPT: usize = 54;
const CLOCK_GETTIME: usize = 228;
const CLOCK_NANOSLEEP: usize = 230;

// Errors.
const EIO: isize = 5;
const EAGAIN: isize = 11;
const EMSGSIZE: isize = 90;

// Address families, socket types and protocols.
const AF_INET: usize = 2;
const AF_PACKET: usize = 17;
const SOCK_DGRAM: usize = 2;
const SOCK_RAW: usize = 3;
const ETH_P_ALL: u16 = 0x0003;
const ETH_P_IP: u16 = 0x0800;
const ETH_P_ARP: u16 = 0x0806;
const PRIVATE_ETHER_TYPE: u16 = 0x88b5;
const FANOUT_ETHER_TYPE: u16 = 0x88b6;
const VLAN_ETHER_TYPE: u16 = 0x8100;
const IPPROTO_UDP: u8 = 17;
const ARPHRD_ETHER: u16 = 1;
const ARPOP_REQUEST: u16 = 1;

// Socket options, flags of the calls and `ioctl`s.
const SOL_SOCKET: usize = 1;
const SOL_PACKET: usize = 263;
const SO_RCVBUF: usize = 8;
const SO_RCVTIMEO: usize = 20;
const SO_ATTACH_FILTER: usize = 26;
const SO_DETACH_FILTER: usize = 27;
const PACKET_AUXDATA: usize = 8;
const PACKET_FANOUT: usize = 18;
const PACKET_FANOUT_LB: i32 = 1;
const PACKET_BROADCAST: u8 = 1;
const PACKET_OUTGOING: u8 = 4;
const TP_STATUS_USER: u32 = 1;
const MSG_PEEK: usize = 0x2;
const MSG_CTRUNC: i32 = 0x8;
const MSG_TRUNC: usize = 0x20;
const MSG_DONTWAIT: usize = 0x40;
const SIOCGIFFLAGS: usize = 0x8913;
const SIOCGIFHWADDR: usize = 0x8927;
const SIOCGIFINDEX: usize = 0x8933;
const IFF_UP: u16 = 0x1;
const IFF_BROADCAST: u16 = 0x2;
const CLOCK_REALTIME: usize = 0;
const CLOCK_MONOTONIC: usize = 1;

// `struct ifreq`: the name, then the union.
const IFREQ_SIZE: usize = 40;
const IFR_IFINDEX: usize = 16;
const IFR_FLAGS: usize = 16;
const IFR_HWADDR_FAMILY: usize = 16;
const IFR_HWADDR_DATA: usize = 18;

// `struct sockaddr_ll`.
const SLL_SIZE: usize = 20;
const SLL_FAMILY: usize = 0;
const SLL_PROTOCOL: usize = 2;
const SLL_IFINDEX: usize = 4;
const SLL_HATYPE: usize = 8;
const SLL_PKTTYPE: usize = 10;
const SLL_HALEN: usize = 11;
const SLL_ADDR: usize = 12;

// `struct msghdr`, `struct iovec` and `struct cmsghdr`.
const MSGHDR_SIZE: usize = 56;
const MSG_NAME: usize = 0;
const MSG_NAMELEN: usize = 8;
const MSG_IOV: usize = 16;
const MSG_IOVLEN: usize = 24;
const MSG_CONTROL: usize = 32;
const MSG_CONTROLLEN: usize = 40;
const MSG_FLAGS: usize = 48;
const CMSGHDR_SIZE: usize = 16;
const CMSG_LEVEL: usize = 8;
const CMSG_TYPE: usize = 12;

/// `struct tpacket_auxdata`, 20 bytes, and the `CMSG_LEN` and `CMSG_SPACE` of
/// one.
const AUXDATA_SIZE: usize = 20;
const AUXDATA_CMSG_LEN: usize = CMSGHDR_SIZE + AUXDATA_SIZE;
const AUXDATA_CMSG_SPACE: usize = 40;
const TP_STATUS: usize = 0;
const TP_LEN: usize = 4;
const TP_SNAPLEN: usize = 8;
const TP_MAC: usize = 12;
const TP_NET: usize = 14;
const TP_VLAN_TCI: usize = 16;
const TP_VLAN_TPID: usize = 18;

/// `struct sock_fprog`: the length, and at offset 8 the instructions.
const SOCK_FPROG_SIZE: usize = 16;
/// Where the classic BPF program finds the packet type and the payload offset.
const SKF_AD_PKTTYPE: u32 = 0xffff_f004;
const SKF_AD_PAY_OFFSET: u32 = 0xffff_f034;

const ETH_ALEN: usize = 6;
const ARP_PKT_LEN: usize = 28;
const ETH_HDR_LEN: usize = 14;
const ARP_FRAME_LEN: usize = ETH_HDR_LEN + ARP_PKT_LEN;
const VLAN_FRAME_LEN: usize = 1518;
const ETH_FRAME_LEN: usize = 1514;
const IPV4_HEADER_LEN: usize = 20;
const UDP_HEADER_LEN: usize = 8;
const DHCP_PAYLOAD_LEN: usize = 300;
const DHCP_L3_PACKET_LEN: usize = IPV4_HEADER_LEN + UDP_HEADER_LEN + DHCP_PAYLOAD_LEN;
const BOOTP_XID_OFFSET: usize = 4;
const DHCP_COOKIE_OFFSET: usize = 236;
const DHCP_OPTIONS_OFFSET: usize = 240;
const DHCP_RECEIVE_DEADLINE_MS: i64 = 1500;
const DHCP_RECEIVE_PACKET_LIMIT: usize = 256;

const LOCAL_IP: [u8; 4] = [10, 0, 2, 15];
const GATEWAY: [u8; 4] = [10, 0, 2, 2];
const RECV_MAX_ATTEMPTS: usize = 8;
const BROADCAST: [u8; ETH_ALEN] = [0xff; ETH_ALEN];

/// An interface name, padded with zeros.
type Ifname = [u8; 8];
const VETH1: Ifname = *b"veth1\0\0\0";
const VETH2: Ifname = *b"veth2\0\0\0";

fn close(fd: usize) {
    syscall(CLOSE, &[fd]);
}

fn socket(domain: usize, kind: usize, protocol: u16) -> isize {
    syscall(SOCKET, &[domain, kind, protocol.to_be() as usize])
}

/// The descriptor of a socket, which must be made.
#[track_caller]
fn fd_of(result: isize) -> usize {
    assert!(result >= 0, "socket: {result}");
    result as usize
}

fn bind(fd: usize, address: UPtr<u8>) -> isize {
    syscall(BIND, &[fd, address.0, SLL_SIZE])
}

fn setsockopt(fd: usize, level: usize, name: usize, value: usize, len: usize) -> isize {
    syscall(SETSOCKOPT, &[fd, level, name, value, len])
}

fn sendto(fd: usize, data: UPtr<u8>, len: usize, to: UPtr<u8>) -> isize {
    syscall(SENDTO, &[fd, data.0, len, 0, to.0, SLL_SIZE])
}

fn recv(fd: usize, buffer: UPtr<u8>, len: usize, flags: usize) -> isize {
    syscall(RECVFROM, &[fd, buffer.0, len, flags, 0, 0])
}

fn recvfrom(
    fd: usize,
    buffer: UPtr<u8>,
    len: usize,
    flags: usize,
    from: UPtr<u8>,
    from_len: UPtr<u32>,
) -> isize {
    syscall(RECVFROM, &[fd, buffer.0, len, flags, from.0, from_len.0])
}

/// `usleep`.
fn usleep(m: &mut User, microseconds: i64) {
    let time = m.value([0, microseconds * 1000]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, time.0, 0]);
}

/// `len` zero bytes.
#[track_caller]
fn zeroed(m: &mut User, len: usize) -> UPtr<u8> {
    let at = m.room::<u8>(len);
    let zeros = [0; 64];
    for offset in (0..len).step_by(zeros.len()) {
        at.at(offset).put(&zeros[..zeros.len().min(len - offset)]);
    }
    at
}

/// The `N` bytes at `at`.
fn array<const N: usize>(at: UPtr<u8>) -> [u8; N] {
    let mut bytes = [0; N];
    at.get(&mut bytes);
    bytes
}

/// A zeroed `struct ifreq` with the name `ifname`.
fn ifreq(m: &mut User, ifname: &Ifname) -> UPtr<u8> {
    let ifr = zeroed(m, IFREQ_SIZE);
    ifr.put(ifname);
    ifr
}

/// `DiscoverIfname`: the first of `eth0` to `eth20` that there is.
fn discover_ifname(mut m: User) -> Ifname {
    const ETH0: Ifname = *b"eth0\0\0\0\0";
    let sock = socket(AF_INET, SOCK_DGRAM, 0);
    if sock < 0 {
        return ETH0;
    }
    let sock = sock as usize;
    for i in 0..=20u8 {
        let mut name = ETH0;
        if i < 10 {
            name[3] = b'0' + i;
        } else {
            name[3] = b'0' + i / 10;
            name[4] = b'0' + i % 10;
        }
        let ifr = ifreq(&mut m, &name);
        if syscall(IOCTL, &[sock, SIOCGIFINDEX, ifr.0]) == 0 {
            close(sock);
            return name;
        }
    }
    close(sock);
    ETH0
}

/// `GetIfIndex`: the index of the interface, or -1.
fn get_if_index(mut m: User, any_fd: usize, ifname: &Ifname) -> i32 {
    let ifr = ifreq(&mut m, ifname);
    if syscall(IOCTL, &[any_fd, SIOCGIFINDEX, ifr.0]) < 0 {
        return -1;
    }
    ifr.field::<i32>(IFR_IFINDEX).load()
}

/// `GetIfHwaddr`: the Ethernet address of the interface.
fn get_if_hwaddr(mut m: User, any_fd: usize, ifname: &Ifname) -> Option<[u8; ETH_ALEN]> {
    let ifr = ifreq(&mut m, ifname);
    if syscall(IOCTL, &[any_fd, SIOCGIFHWADDR, ifr.0]) != 0
        || ifr.field::<u16>(IFR_HWADDR_FAMILY).load() != ARPHRD_ETHER
    {
        return None;
    }
    Some(array(ifr.at(IFR_HWADDR_DATA)))
}

/// `IsUpBroadcastInterface`.
fn is_up_broadcast_interface(mut m: User, any_fd: usize, ifname: &Ifname) -> bool {
    let ifr = ifreq(&mut m, ifname);
    if syscall(IOCTL, &[any_fd, SIOCGIFFLAGS, ifr.0]) != 0 {
        return false;
    }
    let flags = ifr.field::<u16>(IFR_FLAGS).load();
    flags & (IFF_UP | IFF_BROADCAST) == IFF_UP | IFF_BROADCAST
}

/// `ProbeIfindex`: the index of the interface, or -1.
fn probe_ifindex(m: User, ifname: &Ifname) -> i32 {
    let ctrl = socket(AF_INET, SOCK_DGRAM, 0);
    if ctrl < 0 {
        return -1;
    }
    let index = get_if_index(m, ctrl as usize, ifname);
    close(ctrl as usize);
    index
}

fn write_be16(out: &mut [u8], value: u16) {
    out[..2].copy_from_slice(&value.to_be_bytes());
}

fn write_be32(out: &mut [u8], value: u32) {
    out[..4].copy_from_slice(&value.to_be_bytes());
}

fn add_checksum_words(mut sum: u32, data: &[u8]) -> u32 {
    let words = data.chunks_exact(2);
    let rest = words.remainder();
    for word in words {
        sum += u32::from(u16::from_be_bytes([word[0], word[1]]));
    }
    if let [last] = rest {
        sum += u32::from(*last) << 8;
    }
    sum
}

fn finish_checksum(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// The sum over the pseudo header and the datagram of a DHCP packet.
fn udp_sum(packet: &[u8]) -> u32 {
    let udp_len = (UDP_HEADER_LEN + DHCP_PAYLOAD_LEN) as u16;
    let [high, low] = udp_len.to_be_bytes();
    let pseudo = [0, IPPROTO_UDP, high, low];
    let sum = add_checksum_words(0, &packet[12..20]);
    let sum = add_checksum_words(sum, &pseudo);
    add_checksum_words(sum, &packet[IPV4_HEADER_LEN..][..usize::from(udp_len)])
}

/// `BuildDhcpPacket`: an IPv4 packet with a DHCP discover, or an offer.
fn build_dhcp_packet(
    reply: bool,
    xid: u32,
    client_mac: &[u8; ETH_ALEN],
) -> [u8; DHCP_L3_PACKET_LEN] {
    let mut packet = [0; DHCP_L3_PACKET_LEN];
    let (ip, rest) = packet.split_at_mut(IPV4_HEADER_LEN);
    let (udp, dhcp) = rest.split_at_mut(UDP_HEADER_LEN);

    ip[0] = 0x45;
    write_be16(&mut ip[2..], DHCP_L3_PACKET_LEN as u16);
    write_be16(&mut ip[4..], xid as u16);
    write_be16(&mut ip[6..], 0x4000); // Don't fragment.
    ip[8] = 64;
    ip[9] = IPPROTO_UDP;
    if reply {
        ip[12..16].copy_from_slice(&[111, 111, 11, 1]);
    }
    ip[16..20].fill(0xff);

    write_be16(udp, if reply { 67 } else { 68 });
    write_be16(&mut udp[2..], if reply { 68 } else { 67 });
    write_be16(&mut udp[4..], (UDP_HEADER_LEN + DHCP_PAYLOAD_LEN) as u16);

    dhcp[0] = if reply { 2 } else { 1 }; // BOOTREPLY / BOOTREQUEST.
    dhcp[1] = 1; // Ethernet.
    dhcp[2] = ETH_ALEN as u8;
    write_be32(&mut dhcp[BOOTP_XID_OFFSET..], xid);
    write_be16(&mut dhcp[10..], 0x8000); // Broadcast reply requested.
    if reply {
        dhcp[16..20].copy_from_slice(&[111, 111, 11, 42]);
    }
    dhcp[28..28 + ETH_ALEN].copy_from_slice(client_mac);
    write_be32(&mut dhcp[DHCP_COOKIE_OFFSET..], 0x6382_5363);
    dhcp[DHCP_OPTIONS_OFFSET] = 53; // DHCP message type.
    dhcp[DHCP_OPTIONS_OFFSET + 1] = 1;
    dhcp[DHCP_OPTIONS_OFFSET + 2] = if reply { 2 } else { 1 }; // OFFER / DISCOVER.
    dhcp[DHCP_OPTIONS_OFFSET + 3] = 255; // END.

    let checksum = finish_checksum(add_checksum_words(0, &packet[..IPV4_HEADER_LEN]));
    write_be16(&mut packet[10..], checksum);
    let checksum = finish_checksum(udp_sum(&packet));
    let checksum = if checksum == 0 { 0xffff } else { checksum };
    write_be16(&mut packet[IPV4_HEADER_LEN + 6..], checksum);
    packet
}

/// `MatchesDhcpXid`.
fn matches_dhcp_xid(data: &[u8], l3_offset: usize, xid: u32) -> bool {
    let at = l3_offset + IPV4_HEADER_LEN + UDP_HEADER_LEN + BOOTP_XID_OFFSET;
    at + 4 <= data.len() && data[at..at + 4] == xid.to_be_bytes()
}

/// `HasValidDhcpPacketChecksums`.
fn has_valid_dhcp_packet_checksums(packet: &[u8]) -> bool {
    packet.len() == DHCP_L3_PACKET_LEN
        && finish_checksum(add_checksum_words(0, &packet[..IPV4_HEADER_LEN])) == 0
        && finish_checksum(udp_sum(packet)) == 0
}

/// `MonotonicMillis`.
fn monotonic_millis(mut m: User) -> i64 {
    let now = m.value([0i64; 2]);
    if syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, now.0]) != 0 {
        return -1;
    }
    let [seconds, nanoseconds] = now.load();
    seconds * 1000 + nanoseconds / 1_000_000
}

/// The ARP request of the local address for the gateway.
fn arp_request(local_mac: &[u8; ETH_ALEN]) -> [u8; ARP_PKT_LEN] {
    let mut arp = [0; ARP_PKT_LEN];
    write_be16(&mut arp[0..], ARPHRD_ETHER);
    write_be16(&mut arp[2..], ETH_P_IP);
    arp[4] = 6;
    arp[5] = 4;
    write_be16(&mut arp[6..], ARPOP_REQUEST);
    arp[8..14].copy_from_slice(local_mac);
    arp[14..18].copy_from_slice(&LOCAL_IP);
    // The target hardware address stays 0.
    arp[24..28].copy_from_slice(&GATEWAY);
    arp
}

/// `BuildArpRequest`: the broadcast frame with that request.
fn arp_frame(local_mac: &[u8; ETH_ALEN]) -> [u8; ARP_FRAME_LEN] {
    let mut frame = [0; ARP_FRAME_LEN];
    frame[0..6].copy_from_slice(&BROADCAST);
    frame[6..12].copy_from_slice(local_mac);
    write_be16(&mut frame[12..], ETH_P_ARP);
    frame[ETH_HDR_LEN..].copy_from_slice(&arp_request(local_mac));
    frame
}

/// A zeroed `sockaddr_ll` of this family, with the protocol and interface.
fn link_address(m: &mut User, protocol: u16, ifindex: i32) -> UPtr<u8> {
    let sa = zeroed(m, SLL_SIZE);
    sa.field::<u16>(SLL_FAMILY).store(AF_PACKET as u16);
    sa.field::<u16>(SLL_PROTOCOL).store(protocol.to_be());
    sa.field::<i32>(SLL_IFINDEX).store(ifindex);
    sa
}

/// A destination: that address with a hardware address. `MakeDstLL` is one
/// with `ETH_P_ARP` and the broadcast address.
fn destination(m: &mut User, protocol: u16, ifindex: i32) -> UPtr<u8> {
    let sa = link_address(m, protocol, ifindex);
    sa.field::<u16>(SLL_HATYPE).store(ARPHRD_ETHER);
    sa.at(SLL_HALEN).store(ETH_ALEN as u8);
    sa.at(SLL_ADDR).put(&BROADCAST);
    sa
}

fn sll_protocol(sa: UPtr<u8>) -> u16 {
    u16::from_be(sa.field::<u16>(SLL_PROTOCOL).load())
}

fn pkttype(sa: UPtr<u8>) -> u8 {
    sa.at(SLL_PKTTYPE).load()
}

/// `ValidateSll`.
#[track_caller]
fn validate_sll(sll: UPtr<u8>, frame: &[u8]) {
    assert_eq!(usize::from(sll.field::<u16>(SLL_FAMILY).load()), AF_PACKET);
    let protocol = sll_protocol(sll);
    assert_ne!(protocol, 0);
    if frame.len() >= ETH_HDR_LEN {
        assert_eq!(protocol, u16::from_be_bytes([frame[12], frame[13]]));
    }
    assert_eq!(sll.field::<u16>(SLL_HATYPE).load(), ARPHRD_ETHER);
    assert_eq!(usize::from(sll.at(SLL_HALEN).load()), ETH_ALEN);
    assert_ne!(array::<ETH_ALEN>(sll.at(SLL_ADDR)), [0; ETH_ALEN]);
}

/// `Stimulate`: three ARP requests, so that the gateway answers.
fn stimulate(mut m: User, tx_fd: usize, ifindex: i32, local_mac: &[u8; ETH_ALEN]) {
    let dst = destination(&mut m, ETH_P_ARP, ifindex);
    let frame = m.bytes(&arp_frame(local_mac));
    for _ in 0..3 {
        sendto(tx_fd, frame, ARP_FRAME_LEN, dst);
        usleep(&mut m, 20 * 1000);
    }
}

/// `MakeBoundRaw`: a `SOCK_RAW` socket bound to the interface, with a receive
/// timeout of 1 s; its descriptor, or -1, and the address of the interface.
fn make_bound_raw(mut m: User, ifname: &Ifname, ifindex: i32) -> (isize, [u8; ETH_ALEN]) {
    let failed = (-1, [0; ETH_ALEN]);
    let fd = socket(AF_PACKET, SOCK_RAW, 0);
    if fd < 0 {
        return failed;
    }
    let fd = fd as usize;
    let sa = link_address(&mut m, ETH_P_ALL, ifindex);
    if bind(fd, sa) < 0 {
        close(fd);
        return failed;
    }
    let Some(mac) = get_if_hwaddr(m, fd, ifname) else {
        close(fd);
        return failed;
    };
    let timeout = m.value([1i64, 0]);
    if setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, timeout.0, 16) < 0 {
        close(fd);
        return failed;
    }
    (fd as isize, mac)
}

/// `AttachFilter`, with the classic BPF instructions `(code, jt, jf, k)`.
fn attach_filter(mut m: User, fd: usize, filter: &[(u16, u8, u8, u32)]) -> isize {
    let instructions = m.room::<u8>(filter.len() * 8);
    for (i, &(code, jt, jf, k)) in filter.iter().enumerate() {
        let at = instructions.at(i * 8);
        at.field::<u16>(0).store(code);
        at.at(2).store(jt);
        at.at(3).store(jf);
        at.field::<u32>(4).store(k);
    }
    let program = zeroed(&mut m, SOCK_FPROG_SIZE);
    program.field::<u16>(0).store(filter.len() as u16);
    program.field::<usize>(8).store(instructions.0);
    setsockopt(fd, SOL_SOCKET, SO_ATTACH_FILTER, program.0, SOCK_FPROG_SIZE)
}

/// `RET #0xffffffff`: the whole packet.
const ACCEPT_ALL: [(u16, u8, u8, u32); 1] = [(0x06, 0, 0, u32::MAX)];

/// A `msghdr`, zeroed but for the name, the `iovlen` entries at `iov` and the
/// control buffer.
fn msghdr(
    m: &mut User,
    name: (usize, usize),
    iov: (usize, usize),
    control: (usize, usize),
) -> UPtr<u8> {
    let msg = zeroed(m, MSGHDR_SIZE);
    msg.field::<usize>(MSG_NAME).store(name.0);
    msg.field::<u32>(MSG_NAMELEN).store(name.1 as u32);
    msg.field::<usize>(MSG_IOV).store(iov.0);
    msg.field::<usize>(MSG_IOVLEN).store(iov.1);
    msg.field::<usize>(MSG_CONTROL).store(control.0);
    msg.field::<usize>(MSG_CONTROLLEN).store(control.1);
    msg
}

/// `RawSendtoAndSendmsg`.
fn raw_sendto_and_sendmsg(mut m: User) {
    let ifname = discover_ifname(m);
    let ifindex = probe_ifindex(m, &ifname);
    if ifindex < 0 {
        skip("there is no usable NIC");
        return;
    }

    let raw_fd = fd_of(socket(AF_PACKET, SOCK_RAW, ETH_P_ALL));

    let local_mac = get_if_hwaddr(m, raw_fd, &ifname).expect("SIOCGIFHWADDR");
    let frame = m.bytes(&arp_frame(&local_mac));
    let dst = destination(&mut m, ETH_P_ARP, ifindex);

    // 1a: sendto
    assert_eq!(
        sendto(raw_fd, frame, ARP_FRAME_LEN, dst),
        ARP_FRAME_LEN as isize
    );

    // 1b: sendmsg single iovec
    let iov = m.value([frame.0, ARP_FRAME_LEN]);
    let msg = msghdr(&mut m, (dst.0, SLL_SIZE), (iov.0, 1), (0, 0));
    assert_eq!(
        syscall(SENDMSG, &[raw_fd, msg.0, 0]),
        ARP_FRAME_LEN as isize
    );
    close(raw_fd);
}

/// `SendmsgIovecGather`.
fn sendmsg_iovec_gather(mut m: User) {
    let ifname = discover_ifname(m);
    let ifindex = probe_ifindex(m, &ifname);
    if ifindex < 0 {
        skip("there is no usable NIC");
        return;
    }

    let raw_fd = fd_of(socket(AF_PACKET, SOCK_RAW, ETH_P_ALL));

    let local_mac = get_if_hwaddr(m, raw_fd, &ifname).expect("SIOCGIFHWADDR");
    let frame = arp_frame(&local_mac);

    // Split frame into 2 segments: eth header(14) + arp payload(28)
    let part1 = m.bytes(&frame[..ETH_HDR_LEN]);
    let part2 = m.bytes(&frame[ETH_HDR_LEN..]);
    let iov = m.value([part1.0, ETH_HDR_LEN, part2.0, ARP_PKT_LEN]);
    let dst = destination(&mut m, ETH_P_ARP, ifindex);
    let msg = msghdr(&mut m, (dst.0, SLL_SIZE), (iov.0, 2), (0, 0));

    assert_eq!(
        syscall(SENDMSG, &[raw_fd, msg.0, 0]),
        ARP_FRAME_LEN as isize
    );
    close(raw_fd);
}

/// `RecvfromReturnsDataAndSockaddrLl`.
fn recvfrom_returns_data_and_sockaddr_ll(mut m: User) {
    const CAPACITY: usize = ETH_FRAME_LEN + 64;
    let ifname = discover_ifname(m);
    let ifindex = probe_ifindex(m, &ifname);
    if ifindex < 0 {
        skip("there is no usable NIC");
        return;
    }

    let (raw_fd, local_mac) = make_bound_raw(m, &ifname, ifindex);
    let raw_fd = fd_of(raw_fd);

    stimulate(m, raw_fd, ifindex, &local_mac);

    let rbuf = m.room::<u8>(CAPACITY);
    let from = m.room::<u8>(SLL_SIZE);
    let from_len = m.room::<u32>(1);
    let mut got_inbound = false;
    let mut n = -1;
    // Poll in bounded nonblocking steps while waiting for the stimulated traffic.
    for _attempt in 0..RECV_MAX_ATTEMPTS {
        from.put(&[0; SLL_SIZE]);
        from_len.store(SLL_SIZE as u32);
        n = recvfrom(raw_fd, rbuf, CAPACITY, MSG_DONTWAIT, from, from_len);
        if n < 0 {
            if n == -EAGAIN {
                usleep(&mut m, 50 * 1000);
                continue;
            }
            break;
        }
        if pkttype(from) == PACKET_OUTGOING {
            continue; // skip locally-originated loopback packets
        }
        got_inbound = true;
        break;
    }

    // Without an inbound frame the test is skipped.
    if got_inbound && n >= 0 {
        assert!(n > 0);
        let frame: [u8; CAPACITY] = array(rbuf);
        validate_sll(from, &frame[..n as usize]);
    } else {
        skip("there is no inbound frame");
    }
    close(raw_fd);
}

/// `RecvmsgIovecScatter`.
fn recvmsg_iovec_scatter(mut m: User) {
    const SEG0: usize = 16;
    let ifname = discover_ifname(m);
    let ifindex = probe_ifindex(m, &ifname);
    if ifindex < 0 {
        skip("there is no usable NIC");
        return;
    }

    let (raw_fd, local_mac) = make_bound_raw(m, &ifname, ifindex);
    let raw_fd = fd_of(raw_fd);

    stimulate(m, raw_fd, ifindex, &local_mac);

    // Scatter into 2 buffers: first 16 bytes + remainder
    let seg0 = m.room::<u8>(SEG0);
    let seg1 = m.room::<u8>(ETH_FRAME_LEN);
    let iov = m.value([seg0.0, 0, seg1.0, 0]);
    let from = m.room::<u8>(SLL_SIZE);
    let msg = msghdr(&mut m, (from.0, SLL_SIZE), (iov.0, 2), (0, 0));

    let mut got_inbound = false;
    let mut n = -1;
    for _attempt in 0..RECV_MAX_ATTEMPTS {
        from.put(&[0; SLL_SIZE]);
        msg.field::<u32>(MSG_NAMELEN).store(SLL_SIZE as u32);
        // reset iov lengths (must restore after being modified by recvmsg)
        iov.field::<usize>(8).store(SEG0);
        iov.field::<usize>(24).store(ETH_FRAME_LEN);
        n = syscall(RECVMSG, &[raw_fd, msg.0, MSG_DONTWAIT]);
        if n < 0 {
            if n == -EAGAIN {
                usleep(&mut m, 50 * 1000);
                continue;
            }
            break;
        }
        if pkttype(from) == PACKET_OUTGOING {
            continue;
        }
        got_inbound = true;
        break;
    }

    // Without an inbound frame the test is skipped.
    if got_inbound && n >= 0 {
        // Assemble the actual contents of the two iovecs
        let len = n as usize;
        let take0 = len.min(SEG0);
        let take1 = len.saturating_sub(SEG0);
        assert_eq!((take0 + take1) as isize, n);

        let mut joined = [0; ETH_FRAME_LEN + 64];
        seg0.get(&mut joined[..take0]);
        seg1.get(&mut joined[take0..take0 + take1]);

        // Validate assembled frame: ethertype matches sll_protocol
        assert!(len >= ETH_HDR_LEN, "received frame too short ({n})");
        assert_eq!(
            u16::from_be_bytes([joined[12], joined[13]]),
            sll_protocol(from)
        );

        validate_sll(from, &joined[..len]);
    } else {
        skip("there is no inbound frame");
    }
    close(raw_fd);
}

/// `DgramSendReturnsLayer3PayloadLen`.
fn dgram_send_returns_layer3_payload_len(mut m: User) {
    let ifname = discover_ifname(m);
    let ifindex = probe_ifindex(m, &ifname);
    if ifindex < 0 {
        skip("there is no usable NIC");
        return;
    }

    let dgram_fd = fd_of(socket(AF_PACKET, SOCK_DGRAM, ETH_P_ALL));

    // bind to interface
    let sa = link_address(&mut m, ETH_P_ALL, ifindex);
    assert_eq!(bind(dgram_fd, sa), 0);

    let local_mac = get_if_hwaddr(m, dgram_fd, &ifname).expect("SIOCGIFHWADDR");

    // DGRAM sends only L3 payload (ARP 28 bytes), kernel adds Ethernet header
    let arp = m.bytes(&arp_request(&local_mac));
    let dst = destination(&mut m, ETH_P_ARP, ifindex);

    assert_eq!(
        sendto(dgram_fd, arp, ARP_PKT_LEN, dst),
        ARP_PKT_LEN as isize
    );
    close(dgram_fd);
}

/// The frame of a DHCP packet in an Ethernet header.
const DHCP_FRAME_LEN: usize = ETH_HDR_LEN + DHCP_L3_PACKET_LEN;

/// `DgramIpv4BroadcastBuildsLinuxCompatibleEthernetFrame`.
fn dgram_ipv4_broadcast_builds_linux_compatible_ethernet_frame(mut m: User) {
    let ctrl = fd_of(socket(AF_INET, SOCK_DGRAM, 0));
    let ifindex = get_if_index(m, ctrl, &VETH1);
    assert!(
        ifindex > 0,
        "required AF_PACKET fixture veth1 is unavailable"
    );
    assert!(is_up_broadcast_interface(m, ctrl, &VETH1));

    let local_mac = get_if_hwaddr(m, ctrl, &VETH1).expect("SIOCGIFHWADDR");

    // Linux outgoing packet taps are delivered through the ETH_P_ALL hook.
    // The udhcpc-compatible socket under test remains SOCK_DGRAM/ETH_P_IP.
    let observer = socket(AF_PACKET, SOCK_RAW, ETH_P_ALL);
    let sender = socket(AF_PACKET, SOCK_DGRAM, ETH_P_IP);
    let observer = fd_of(observer);
    let sender = fd_of(sender);

    let bind_addr = link_address(&mut m, ETH_P_ALL, ifindex);
    assert_eq!(bind(observer, bind_addr), 0);
    bind_addr.field::<u16>(SLL_PROTOCOL).store(ETH_P_IP.to_be());
    assert_eq!(bind(sender, bind_addr), 0);

    let run = 1;
    let xid = 0x4435_4300 ^ ((syscall(GETPID, &[]) as u32) << 8) ^ run;
    let packet = build_dhcp_packet(false, xid, &local_mac);
    assert!(has_valid_dhcp_packet_checksums(&packet));

    let dst = destination(&mut m, ETH_P_IP, ifindex);
    let data = m.bytes(&packet);
    assert_eq!(
        sendto(sender, data, packet.len(), dst),
        packet.len() as isize
    );

    let frame = m.room::<u8>(DHCP_FRAME_LEN);
    let from = zeroed(&mut m, SLL_SIZE);
    let from_len = m.value(SLL_SIZE as u32);
    let mut received = -1;
    let mut found = false;
    let mut observed = 0;
    let start = monotonic_millis(m);
    assert!(start >= 0);
    let deadline = start + DHCP_RECEIVE_DEADLINE_MS;
    while observed < DHCP_RECEIVE_PACKET_LIMIT && monotonic_millis(m) < deadline {
        frame.put(&[0; DHCP_FRAME_LEN]);
        from.put(&[0; SLL_SIZE]);
        from_len.store(SLL_SIZE as u32);
        // MSG_TRUNC makes recvfrom return the complete on-wire frame length, so
        // an unexpectedly longer frame cannot pass through buffer truncation.
        received = recvfrom(
            observer,
            frame,
            DHCP_FRAME_LEN,
            MSG_DONTWAIT | MSG_TRUNC,
            from,
            from_len,
        );
        if received < 0 {
            assert_eq!(received, -EAGAIN);
            usleep(&mut m, 10 * 1000);
            continue;
        }
        observed += 1;
        let captured = (received as usize).min(DHCP_FRAME_LEN);
        let bytes: [u8; DHCP_FRAME_LEN] = array(frame);
        if from.field::<i32>(SLL_IFINDEX).load() == ifindex
            && pkttype(from) == PACKET_OUTGOING
            && sll_protocol(from) == ETH_P_IP
            && matches_dhcp_xid(&bytes[..captured], ETH_HDR_LEN, xid)
        {
            found = true;
            break;
        }
    }
    assert!(
        found,
        "timed out waiting for the DHCP outgoing frame after observing {observed} packet(s)"
    );
    assert_eq!(received, DHCP_FRAME_LEN as isize);
    assert_eq!(from_len.load() as usize, SLL_SIZE);
    assert_eq!(usize::from(from.field::<u16>(SLL_FAMILY).load()), AF_PACKET);
    assert_eq!(sll_protocol(from), ETH_P_IP);
    assert_eq!(from.field::<i32>(SLL_IFINDEX).load(), ifindex);
    assert_eq!(from.field::<u16>(SLL_HATYPE).load(), ARPHRD_ETHER);
    assert_eq!(pkttype(from), PACKET_OUTGOING);
    assert_eq!(usize::from(from.at(SLL_HALEN).load()), ETH_ALEN);
    assert_eq!(array::<ETH_ALEN>(from.at(SLL_ADDR)), local_mac);
    assert!(frame.holds(&BROADCAST));
    assert!(frame.at(ETH_ALEN).holds(&local_mac));
    assert_eq!(frame.at(12).load(), 0x08);
    assert_eq!(frame.at(13).load(), 0x00);
    assert!(frame.at(ETH_HDR_LEN).holds(&packet));
    close(sender);
    close(observer);
    close(ctrl);
}

/// `DgramIpv4RecvmsgReportsLinuxCompatibleAuxdata`.
fn dgram_ipv4_recvmsg_reports_linux_compatible_auxdata(mut m: User) {
    let ctrl = fd_of(socket(AF_INET, SOCK_DGRAM, 0));
    let injector_ifindex = get_if_index(m, ctrl, &VETH1);
    let receiver_ifindex = get_if_index(m, ctrl, &VETH2);
    assert!(
        injector_ifindex > 0,
        "required AF_PACKET fixture veth1 is unavailable"
    );
    assert!(
        receiver_ifindex > 0,
        "required AF_PACKET fixture veth2 is unavailable"
    );
    assert!(is_up_broadcast_interface(m, ctrl, &VETH1));
    assert!(is_up_broadcast_interface(m, ctrl, &VETH2));

    let injector_mac = get_if_hwaddr(m, ctrl, &VETH1).expect("SIOCGIFHWADDR");
    let receiver_mac = get_if_hwaddr(m, ctrl, &VETH2).expect("SIOCGIFHWADDR");

    let receiver = socket(AF_PACKET, SOCK_DGRAM, ETH_P_IP);
    let injector = socket(AF_PACKET, SOCK_RAW, ETH_P_IP);
    let receiver = fd_of(receiver);
    let injector = fd_of(injector);

    let receiver_bind = link_address(&mut m, ETH_P_IP, receiver_ifindex);
    assert_eq!(bind(receiver, receiver_bind), 0);
    let enabled = m.value(1i32);
    assert_eq!(
        setsockopt(receiver, SOL_PACKET, PACKET_AUXDATA, enabled.0, 4),
        0
    );

    let injector_bind = link_address(&mut m, ETH_P_IP, injector_ifindex);
    assert_eq!(bind(injector, injector_bind), 0);

    let run = 1;
    let xid = 0x4435_4f00 ^ ((syscall(GETPID, &[]) as u32) << 8) ^ run;
    let packet = build_dhcp_packet(true, xid, &receiver_mac);
    assert!(has_valid_dhcp_packet_checksums(&packet));

    let mut bytes = [0; DHCP_FRAME_LEN];
    bytes[..ETH_ALEN].fill(0xff);
    bytes[ETH_ALEN..2 * ETH_ALEN].copy_from_slice(&injector_mac);
    write_be16(&mut bytes[12..], ETH_P_IP);
    bytes[ETH_HDR_LEN..].copy_from_slice(&packet);
    let frame = m.bytes(&bytes);

    let dst = destination(&mut m, ETH_P_IP, injector_ifindex);
    assert_eq!(
        sendto(injector, frame, DHCP_FRAME_LEN, dst),
        DHCP_FRAME_LEN as isize
    );

    let received = m.room::<u8>(DHCP_L3_PACKET_LEN);
    let from = m.room::<u8>(SLL_SIZE);
    let control = m.room::<u8>(AUXDATA_CMSG_SPACE);
    let iov = m.value([0usize; 2]);
    let msg = zeroed(&mut m, MSGHDR_SIZE);
    let mut received_len = -1;
    let mut found = false;
    let mut observed = 0;
    let start = monotonic_millis(m);
    assert!(start >= 0);
    let deadline = start + DHCP_RECEIVE_DEADLINE_MS;
    while observed < DHCP_RECEIVE_PACKET_LIMIT && monotonic_millis(m) < deadline {
        received.put(&[0; DHCP_L3_PACKET_LEN]);
        from.put(&[0; SLL_SIZE]);
        control.put(&[0; AUXDATA_CMSG_SPACE]);
        iov.store([received.0, DHCP_L3_PACKET_LEN]);
        msg.put(&[0; MSGHDR_SIZE]);
        msg.field::<usize>(MSG_NAME).store(from.0);
        msg.field::<u32>(MSG_NAMELEN).store(SLL_SIZE as u32);
        msg.field::<usize>(MSG_IOV).store(iov.0);
        msg.field::<usize>(MSG_IOVLEN).store(1);
        msg.field::<usize>(MSG_CONTROL).store(control.0);
        msg.field::<usize>(MSG_CONTROLLEN).store(AUXDATA_CMSG_SPACE);
        received_len = syscall(RECVMSG, &[receiver, msg.0, MSG_DONTWAIT]);
        if received_len < 0 {
            assert_eq!(received_len, -EAGAIN);
            usleep(&mut m, 10 * 1000);
            continue;
        }
        observed += 1;
        let bytes: [u8; DHCP_L3_PACKET_LEN] = array(received);
        if from.field::<i32>(SLL_IFINDEX).load() == receiver_ifindex
            && pkttype(from) == PACKET_BROADCAST
            && sll_protocol(from) == ETH_P_IP
            && matches_dhcp_xid(&bytes[..received_len as usize], 0, xid)
        {
            found = true;
            break;
        }
    }
    assert!(
        found,
        "timed out waiting for the DHCP ingress frame after observing {observed} packet(s)"
    );
    assert_eq!(received_len, packet.len() as isize);
    assert!(received.holds(&packet));
    let flags = msg.field::<i32>(MSG_FLAGS).load();
    assert_eq!(flags & (MSG_TRUNC as i32 | MSG_CTRUNC), 0);
    assert_eq!(msg.field::<u32>(MSG_NAMELEN).load() as usize, SLL_SIZE);
    assert_eq!(usize::from(from.field::<u16>(SLL_FAMILY).load()), AF_PACKET);
    assert_eq!(sll_protocol(from), ETH_P_IP);
    assert_eq!(from.field::<i32>(SLL_IFINDEX).load(), receiver_ifindex);
    assert_eq!(from.field::<u16>(SLL_HATYPE).load(), ARPHRD_ETHER);
    assert_eq!(pkttype(from), PACKET_BROADCAST);
    assert_eq!(usize::from(from.at(SLL_HALEN).load()), ETH_ALEN);
    assert_eq!(array::<ETH_ALEN>(from.at(SLL_ADDR)), injector_mac);

    let mut aux = None;
    let mut aux_count = 0;
    // `CMSG_FIRSTHDR` and `CMSG_NXTHDR`.
    let end = msg.field::<usize>(MSG_CONTROLLEN).load();
    let mut offset = 0;
    while offset + CMSGHDR_SIZE <= end {
        let cmsg = control.at(offset);
        let len = cmsg.field::<usize>(0).load();
        if cmsg.field::<i32>(CMSG_LEVEL).load() == SOL_PACKET as i32
            && cmsg.field::<i32>(CMSG_TYPE).load() == PACKET_AUXDATA as i32
        {
            assert!(len >= AUXDATA_CMSG_LEN);
            aux = Some(cmsg.at(CMSGHDR_SIZE));
            aux_count += 1;
        }
        if len < CMSGHDR_SIZE {
            break;
        }
        offset += len.next_multiple_of(8);
    }
    assert_eq!(aux_count, 1);
    let aux = aux.expect("no PACKET_AUXDATA");
    assert_eq!(aux.field::<u32>(TP_STATUS).load(), TP_STATUS_USER);
    assert_eq!(aux.field::<u32>(TP_LEN).load() as usize, packet.len());
    assert_eq!(aux.field::<u32>(TP_SNAPLEN).load() as usize, packet.len());
    assert_eq!(aux.field::<u16>(TP_MAC).load(), 0);
    assert_eq!(aux.field::<u16>(TP_NET).load(), 0);
    assert_eq!(aux.field::<u16>(TP_VLAN_TCI).load(), 0);
    assert_eq!(aux.field::<u16>(TP_VLAN_TPID).load(), 0);
    close(injector);
    close(receiver);
    close(ctrl);
}

/// An Ethernet frame of `N` bytes to all, from `source`, of the type
/// `ether_type`, and zeros after its header.
fn broadcast_frame<const N: usize>(source: &[u8; ETH_ALEN], ether_type: u16) -> [u8; N] {
    let mut frame = [0; N];
    frame[..ETH_ALEN].fill(0xff);
    frame[ETH_ALEN..2 * ETH_ALEN].copy_from_slice(source);
    write_be16(&mut frame[12..], ether_type);
    frame
}

/// `DgramReceivesHeaderOnlyFrameWithoutFilter`.
fn dgram_receives_header_only_frame_without_filter(mut m: User) {
    let ifindex = probe_ifindex(m, &VETH1);
    assert!(ifindex >= 0, "veth1 must exist");

    let receiver = socket(AF_PACKET, SOCK_DGRAM, 0);
    let sender = socket(AF_PACKET, SOCK_RAW, PRIVATE_ETHER_TYPE);
    let receiver = fd_of(receiver);
    let sender = fd_of(sender);

    let bind_addr = link_address(&mut m, PRIVATE_ETHER_TYPE, ifindex);
    assert_eq!(bind(receiver, bind_addr), 0);
    let timeout = m.value([1i64, 0]);
    assert_eq!(
        setsockopt(receiver, SOL_SOCKET, SO_RCVTIMEO, timeout.0, 16),
        0
    );

    let local_mac = get_if_hwaddr(m, sender, &VETH1).expect("SIOCGIFHWADDR");
    let frame: [u8; ETH_HDR_LEN] = broadcast_frame(&local_mac, PRIVATE_ETHER_TYPE);
    let frame = m.bytes(&frame);

    let dst = destination(&mut m, PRIVATE_ETHER_TYPE, ifindex);
    assert_eq!(
        sendto(sender, frame, ETH_HDR_LEN, dst),
        ETH_HDR_LEN as isize
    );

    let byte = m.value(0xaau8);
    let from = zeroed(&mut m, SLL_SIZE);
    let from_len = m.value(SLL_SIZE as u32);
    // A header-only SOCK_DGRAM packet must be queued.
    assert_eq!(recvfrom(receiver, byte, 1, 0, from, from_len), 0);
    assert_eq!(byte.load(), 0xaa);
    assert_eq!(pkttype(from), PACKET_OUTGOING);
    assert_eq!(sll_protocol(from), PRIVATE_ETHER_TYPE);
    close(sender);
    close(receiver);
}

/// `WildcardRecvmsgTruncAndAuxdata`: a socket made with a protocol is bound to
/// every interface until it is bound.
fn wildcard_recvmsg_trunc_and_auxdata(mut m: User) {
    const SHORT: usize = 8;
    let ifname = discover_ifname(m);
    let ifindex = probe_ifindex(m, &ifname);
    if ifindex < 0 {
        skip("there is no usable NIC");
        return;
    }

    let fd = fd_of(socket(AF_PACKET, SOCK_RAW, ETH_P_ALL));
    let enabled = m.value(1i32);
    assert_eq!(setsockopt(fd, SOL_PACKET, PACKET_AUXDATA, enabled.0, 4), 0);

    let local_mac = get_if_hwaddr(m, fd, &ifname).expect("SIOCGIFHWADDR");
    stimulate(m, fd, ifindex, &local_mac);

    let short_buf = zeroed(&mut m, SHORT);
    let iov = m.value([short_buf.0, SHORT]);
    let from = zeroed(&mut m, SLL_SIZE);
    let control = zeroed(&mut m, AUXDATA_CMSG_SPACE);
    // A name of 1 byte forces address truncation; the kernel must still report
    // the full size.
    let msg = msghdr(
        &mut m,
        (from.0, 1),
        (iov.0, 1),
        (control.0, AUXDATA_CMSG_SPACE),
    );

    let mut n = -1;
    for _attempt in 0..RECV_MAX_ATTEMPTS {
        msg.field::<u32>(MSG_NAMELEN).store(1);
        msg.field::<usize>(MSG_CONTROLLEN).store(AUXDATA_CMSG_SPACE);
        n = syscall(RECVMSG, &[fd, msg.0, MSG_DONTWAIT | MSG_TRUNC]);
        if n >= 0 || n != -EAGAIN {
            break;
        }
        usleep(&mut m, 50 * 1000);
    }
    // Without a frame the test is skipped.
    if n >= 0 {
        assert!(n > SHORT as isize);
        assert_ne!(msg.field::<i32>(MSG_FLAGS).load() & MSG_TRUNC as i32, 0);
        assert_eq!(msg.field::<u32>(MSG_NAMELEN).load() as usize, SLL_SIZE);

        assert!(msg.field::<usize>(MSG_CONTROLLEN).load() >= CMSGHDR_SIZE);
        assert_eq!(control.field::<i32>(CMSG_LEVEL).load(), SOL_PACKET as i32);
        assert_eq!(
            control.field::<i32>(CMSG_TYPE).load(),
            PACKET_AUXDATA as i32
        );
        assert!(control.field::<usize>(0).load() >= AUXDATA_CMSG_LEN);
        let aux = control.at(CMSGHDR_SIZE);
        assert_ne!(aux.field::<u32>(TP_STATUS).load() & TP_STATUS_USER, 0);
        assert_eq!(aux.field::<u32>(TP_LEN).load(), n as u32);
        assert!(aux.field::<u32>(TP_SNAPLEN).load() as usize >= SHORT);
        assert!(usize::from(aux.field::<u16>(TP_NET).load()) >= ETH_HDR_LEN);
    } else {
        skip("there is no usable frame");
    }
    close(fd);
}

/// `PeekDoesNotConsumeFrame`.
fn peek_does_not_consume_frame(mut m: User) {
    const CAPACITY: usize = ETH_FRAME_LEN + 64;
    let ifname = discover_ifname(m);
    let ifindex = probe_ifindex(m, &ifname);
    if ifindex < 0 {
        skip("there is no usable NIC");
        return;
    }

    let (fd, local_mac) = make_bound_raw(m, &ifname, ifindex);
    let fd = fd_of(fd);

    let frame = m.bytes(&arp_frame(&local_mac));
    let dst = destination(&mut m, ETH_P_ARP, ifindex);
    assert_eq!(
        sendto(fd, frame, ARP_FRAME_LEN, dst),
        ARP_FRAME_LEN as isize
    );

    let peek_buf = zeroed(&mut m, CAPACITY);
    let recv_buf = zeroed(&mut m, CAPACITY);
    let peek_from = zeroed(&mut m, SLL_SIZE);
    let recv_from = zeroed(&mut m, SLL_SIZE);
    let peek_len = m.value(SLL_SIZE as u32);
    let recv_len = m.value(SLL_SIZE as u32);
    let peeked = recvfrom(
        fd,
        peek_buf,
        CAPACITY,
        MSG_PEEK | MSG_DONTWAIT,
        peek_from,
        peek_len,
    );
    assert!(peeked > 0);
    let received = recvfrom(fd, recv_buf, CAPACITY, MSG_DONTWAIT, recv_from, recv_len);
    assert_eq!(received, peeked);
    let peeked_bytes: [u8; CAPACITY] = array(peek_buf);
    assert!(recv_buf.holds(&peeked_bytes[..received as usize]));
    assert_eq!(sll_protocol(peek_from), sll_protocol(recv_from));
    assert_eq!(pkttype(peek_from), pkttype(recv_from));
    close(fd);
}

/// `VethAcceptsFullMtuVlanFrame`.
fn veth_accepts_full_mtu_vlan_frame(mut m: User) {
    let ifindex = probe_ifindex(m, &VETH1);
    if ifindex < 0 {
        skip("there is no veth1");
        return;
    }

    let fd = fd_of(socket(AF_PACKET, SOCK_RAW, ETH_P_ALL));
    let local_mac = get_if_hwaddr(m, fd, &VETH1).expect("SIOCGIFHWADDR");

    let bytes: [u8; VLAN_FRAME_LEN] = broadcast_frame(&local_mac, ETH_P_IP);
    let frame = m.bytes(&bytes);

    let dst = destination(&mut m, VLAN_ETHER_TYPE, ifindex);

    assert_eq!(sendto(fd, frame, VLAN_FRAME_LEN, dst), -EMSGSIZE);

    // The same with a VLAN tag.
    frame.at(12).put(&[0x81, 0x00, 0x00, 0x01, 0x08, 0x00]);

    assert_eq!(
        sendto(fd, frame, VLAN_FRAME_LEN, dst),
        VLAN_FRAME_LEN as isize
    );
    close(fd);
}

/// `OutgoingRawFilterPreservesInlineVlanHeader`.
fn outgoing_raw_filter_preserves_inline_vlan_header(mut m: User) {
    const LEN: usize = 96;
    let ifindex = probe_ifindex(m, &VETH1);
    assert!(ifindex >= 0, "veth1 must exist");

    let (receiver, local_mac) = make_bound_raw(m, &VETH1, ifindex);
    let sender = socket(AF_PACKET, SOCK_RAW, ETH_P_ALL);
    let receiver = fd_of(receiver);
    let sender = fd_of(sender);

    let outgoing_vlan = [
        (0x20, 0, 0, SKF_AD_PKTTYPE), // LD W ABS
        (0x15, 0, 3, u32::from(PACKET_OUTGOING)),
        (0x28, 0, 0, 12), // LD H ABS Ethernet EtherType
        (0x15, 0, 1, u32::from(VLAN_ETHER_TYPE)),
        (0x06, 0, 0, u32::MAX),
        (0x06, 0, 0, 0),
    ];
    assert_eq!(attach_filter(m, receiver, &outgoing_vlan), 0);

    let mut bytes: [u8; LEN] = broadcast_frame(&local_mac, VLAN_ETHER_TYPE);
    write_be16(&mut bytes[14..], 0x002a);
    write_be16(&mut bytes[16..], PRIVATE_ETHER_TYPE);
    bytes[18..31].copy_from_slice(b"outgoing-vlan");
    let frame = m.bytes(&bytes);

    let dst = destination(&mut m, VLAN_ETHER_TYPE, ifindex);
    assert_eq!(sendto(sender, frame, LEN, dst), LEN as isize);

    let received = zeroed(&mut m, LEN);
    let from = zeroed(&mut m, SLL_SIZE);
    let from_len = m.value(SLL_SIZE as u32);
    let n = recvfrom(receiver, received, LEN, 0, from, from_len);
    assert_eq!(n, LEN as isize);
    assert_eq!(pkttype(from), PACKET_OUTGOING);
    assert_eq!(sll_protocol(from), VLAN_ETHER_TYPE);
    assert!(received.holds(&bytes));
    close(sender);
    close(receiver);
}

/// The `make_receiver` of the queue, filter and fanout tests: a socket bound to
/// the frames of one type on the interface, or -1.
fn make_receiver(mut m: User, ether_type: u16, ifindex: i32) -> isize {
    let fd = socket(AF_PACKET, SOCK_RAW, 0);
    if fd < 0 {
        return fd;
    }
    let bind_addr = link_address(&mut m, ether_type, ifindex);
    if bind(fd as usize, bind_addr) < 0 {
        close(fd as usize);
        return -1;
    }
    fd
}

/// The `drain` of `ReceiveBufferSizeControlsQueuedBytes`.
fn drain_count(mut m: User, fd: usize) -> usize {
    let buffer = m.room::<u8>(512);
    let mut count = 0;
    while recv(fd, buffer, 512, MSG_DONTWAIT) > 0 {
        count += 1;
    }
    count
}

/// `ReceiveBufferSizeControlsQueuedBytes`.
fn receive_buffer_size_controls_queued_bytes(mut m: User) {
    const LEN: usize = 512;
    let ifindex = probe_ifindex(m, &VETH1);
    assert!(ifindex >= 0, "veth1 must exist");

    let small = make_receiver(m, PRIVATE_ETHER_TYPE, ifindex);
    let large = make_receiver(m, PRIVATE_ETHER_TYPE, ifindex);
    let sender = socket(AF_PACKET, SOCK_RAW, PRIVATE_ETHER_TYPE);
    let small = fd_of(small);
    let large = fd_of(large);
    let sender = fd_of(sender);

    let small_request = m.value(0i32);
    let large_request = m.value(100_000i32);
    assert_eq!(
        setsockopt(small, SOL_SOCKET, SO_RCVBUF, small_request.0, 4),
        0
    );
    assert_eq!(
        setsockopt(large, SOL_SOCKET, SO_RCVBUF, large_request.0, 4),
        0
    );

    let local_mac = get_if_hwaddr(m, sender, &VETH1).expect("SIOCGIFHWADDR");
    let frame: [u8; LEN] = broadcast_frame(&local_mac, PRIVATE_ETHER_TYPE);
    let frame = m.bytes(&frame);

    let dst = destination(&mut m, PRIVATE_ETHER_TYPE, ifindex);

    let mut sent = 0;
    for _ in 0..128 {
        if sendto(sender, frame, LEN, dst) != LEN as isize {
            break;
        }
        sent += 1;
    }
    assert!(sent > 16);

    let small_count = drain_count(m, small);
    let large_count = drain_count(m, large);
    assert!(small_count > 0);
    assert!(
        large_count > small_count,
        "sent={sent} small={small_count} large={large_count}"
    );
    close(sender);
    close(large);
    close(small);
}

/// The `send_one` of the two filter tests: the frame of 96 bytes.
fn send_one(sender: usize, frame: UPtr<u8>, dst: UPtr<u8>) -> isize {
    sendto(sender, frame, 96, dst)
}

/// `ClassicFilterSnaplenAndRuntimeErrorsAreFailClosed`.
fn classic_filter_snaplen_and_runtime_errors_are_fail_closed(mut m: User) {
    const LEN: usize = 96;
    let ifindex = probe_ifindex(m, &VETH1);
    assert!(ifindex >= 0, "veth1 must exist");

    let receiver = make_receiver(m, PRIVATE_ETHER_TYPE, ifindex);
    let timeout = m.value([1i64, 0]);
    if receiver >= 0 {
        setsockopt(receiver as usize, SOL_SOCKET, SO_RCVTIMEO, timeout.0, 16);
    }
    let sender = socket(AF_PACKET, SOCK_RAW, PRIVATE_ETHER_TYPE);
    let receiver = fd_of(receiver);
    let sender = fd_of(sender);

    let local_mac = get_if_hwaddr(m, sender, &VETH1).expect("SIOCGIFHWADDR");
    let frame: [u8; LEN] = broadcast_frame(&local_mac, PRIVATE_ETHER_TYPE);
    let frame = m.bytes(&frame);
    let dst = destination(&mut m, PRIVATE_ETHER_TYPE, ifindex);

    let snap_to_eight = [(0x06, 0, 0, 8)]; // RET #8
    assert_eq!(attach_filter(m, receiver, &snap_to_eight), 0);
    assert_eq!(send_one(sender, frame, dst), LEN as isize);
    let buffer = zeroed(&mut m, 128);
    // MSG_TRUNC must report the filtered snaplen.
    assert_eq!(recv(receiver, buffer, 128, MSG_TRUNC), 8);

    let oob_then_accept = [
        (0x20, 0, 0, 0x7fff_ffff), // LD W ABS, runtime OOB
        (0x06, 0, 0, u32::MAX),
    ];
    assert_eq!(attach_filter(m, receiver, &oob_then_accept), 0);
    assert_eq!(send_one(sender, frame, dst), LEN as isize);
    assert_eq!(recv(receiver, buffer, 128, 0), -EAGAIN);

    let divide_by_zero_then_accept = [
        (0x01, 0, 0, 0), // LDX IMM #0
        (0x3c, 0, 0, 0), // DIV X
        (0x06, 0, 0, u32::MAX),
    ];
    assert_eq!(attach_filter(m, receiver, &divide_by_zero_then_accept), 0);
    assert_eq!(send_one(sender, frame, dst), LEN as isize);
    assert_eq!(recv(receiver, buffer, 128, 0), -EAGAIN);

    let arp_receiver = fd_of(socket(AF_PACKET, SOCK_RAW, 0));
    let arp_bind = link_address(&mut m, ETH_P_ARP, ifindex);
    assert_eq!(bind(arp_receiver, arp_bind), 0);
    assert_eq!(
        setsockopt(arp_receiver, SOL_SOCKET, SO_RCVTIMEO, timeout.0, 16),
        0
    );
    let pay_offset = [
        (0x20, 0, 0, SKF_AD_PAY_OFFSET), // LD W ABS
        (0x16, 0, 0, 0),                 // RET A
    ];
    assert_eq!(attach_filter(m, arp_receiver, &pay_offset), 0);
    frame.at(12).put(&ETH_P_ARP.to_be_bytes());
    dst.field::<u16>(SLL_PROTOCOL).store(ETH_P_ARP.to_be());
    assert_eq!(sendto(sender, frame, LEN, dst), LEN as isize);
    // Linux skb_get_poff returns the network offset for ARP.
    assert_eq!(
        recv(arp_receiver, buffer, 128, MSG_TRUNC),
        ETH_HDR_LEN as isize
    );
    close(arp_receiver);
    close(sender);
    close(receiver);
}

/// `ReplaceAndDetachFilters`, the thread: attaches and detaches filters on `fd`
/// while it succeeds, and stores the error at `error`.
fn replace_and_detach_filters(mut m: User, fd: usize, error: UPtr<i32>) {
    let drop_all = [(0x06, 0, 0, 0)];
    let ignored = m.value(0i32);
    const CONTROL_CYCLES: usize = 256;
    for _cycle in 0..CONTROL_CYCLES {
        let mut result = attach_filter(m, fd, &ACCEPT_ALL);
        if result == 0 {
            result = attach_filter(m, fd, &drop_all);
        }
        if result == 0 {
            result = setsockopt(fd, SOL_SOCKET, SO_DETACH_FILTER, ignored.0, 4);
        }
        if result != 0 {
            let errno = if result < 0 { -result } else { EIO };
            error.store(errno as i32);
            break;
        }
    }
}

/// `FilterReplacementPreservesReceiveState`.
fn filter_replacement_preserves_receive_state(mut m: User) {
    const LEN: usize = 96;
    let ifindex = probe_ifindex(m, &VETH1);
    assert!(ifindex >= 0, "veth1 must exist");

    let receiver = socket(AF_PACKET, SOCK_RAW, 0);
    let sender = socket(AF_PACKET, SOCK_RAW, PRIVATE_ETHER_TYPE);
    let receiver = fd_of(receiver);
    let sender = fd_of(sender);

    let bind_addr = link_address(&mut m, PRIVATE_ETHER_TYPE, ifindex);
    assert_eq!(bind(receiver, bind_addr), 0);
    let timeout = m.value([1i64, 0]);
    assert_eq!(
        setsockopt(receiver, SOL_SOCKET, SO_RCVTIMEO, timeout.0, 16),
        0
    );

    let local_mac = get_if_hwaddr(m, sender, &VETH1).expect("SIOCGIFHWADDR");
    let frame: [u8; LEN] = broadcast_frame(&local_mac, PRIVATE_ETHER_TYPE);
    let frame = m.bytes(&frame);
    let dst = destination(&mut m, PRIVATE_ETHER_TYPE, ifindex);

    assert_eq!(attach_filter(m, receiver, &ACCEPT_ALL), 0);
    assert_eq!(send_one(sender, frame, dst), LEN as isize);
    let buffer = zeroed(&mut m, 128);
    assert_eq!(recv(receiver, buffer, 128, 0), LEN as isize);

    let error = m.value(0i32);
    let own = m;
    let control = spawn(move || replace_and_detach_filters(own, receiver, error));
    control.join();
    assert_eq!(error.load(), 0);

    assert_eq!(attach_filter(m, receiver, &ACCEPT_ALL), 0);
    assert_eq!(send_one(sender, frame, dst), LEN as isize);
    // The filter control path must remain usable after the stress phase.
    assert_eq!(recv(receiver, buffer, 128, 0), LEN as isize);

    let ignored = m.value(0i32);
    assert_eq!(
        setsockopt(receiver, SOL_SOCKET, SO_DETACH_FILTER, ignored.0, 4),
        0
    );
    assert_eq!(send_one(sender, frame, dst), LEN as isize);
    // A detached socket must continue receiving after the stress phase.
    assert_eq!(recv(receiver, buffer, 128, 0), LEN as isize);
    close(sender);
    close(receiver);
}

/// The frames that the fanout test sends.
const FANOUT_FRAMES: usize = 16;

/// The `drain` of the fanout test: counts the frames of this run that `fd` has,
/// and in `seen` each sequence number.
fn drain_fanout(mut m: User, fd: usize, magic: u32, seen: &mut [u32; FANOUT_FRAMES]) -> usize {
    let buffer = m.room::<u8>(128);
    let mut count = 0;
    loop {
        let received = recv(fd, buffer, 128, MSG_DONTWAIT);
        if received <= 0 {
            return count;
        }
        if received < (ETH_HDR_LEN + 8) as isize {
            continue;
        }
        if u32::from_ne_bytes(array(buffer.at(ETH_HDR_LEN))) != magic {
            continue;
        }
        let sequence = i32::from_ne_bytes(array(buffer.at(ETH_HDR_LEN + 4)));
        assert!(
            (0..FANOUT_FRAMES as i32).contains(&sequence),
            "fanout frame has invalid sequence={sequence}"
        );
        seen[sequence as usize] += 1;
        count += 1;
    }
}

/// `FanoutLbDeliversExactlyOneCopyPerFrame`.
fn fanout_lb_delivers_exactly_one_copy_per_frame(mut m: User) {
    const LEN: usize = 96;
    let ifindex = probe_ifindex(m, &VETH1);
    assert!(ifindex >= 0, "veth1 must exist");

    let first = make_receiver(m, FANOUT_ETHER_TYPE, ifindex);
    let second = make_receiver(m, FANOUT_ETHER_TYPE, ifindex);
    let sender = socket(AF_PACKET, SOCK_RAW, FANOUT_ETHER_TYPE);
    let first = fd_of(first);
    let second = fd_of(second);
    let sender = fd_of(sender);

    let fanout = m.value((PACKET_FANOUT_LB << 16) | 0x5a31);
    assert_eq!(setsockopt(first, SOL_PACKET, PACKET_FANOUT, fanout.0, 4), 0);
    assert_eq!(
        setsockopt(second, SOL_PACKET, PACKET_FANOUT, fanout.0, 4),
        0
    );

    let fanout_run = 1;
    let magic = 0x4641_4e4f ^ ((syscall(GETPID, &[]) as u32) << 8) ^ fanout_run;

    let local_mac = get_if_hwaddr(m, sender, &VETH1).expect("SIOCGIFHWADDR");
    let mut bytes: [u8; LEN] = broadcast_frame(&local_mac, FANOUT_ETHER_TYPE);
    bytes[ETH_HDR_LEN..ETH_HDR_LEN + 4].copy_from_slice(&magic.to_ne_bytes());
    let frame = m.bytes(&bytes);

    let dst = destination(&mut m, FANOUT_ETHER_TYPE, ifindex);

    for sequence in 0..FANOUT_FRAMES as i32 {
        frame.at(ETH_HDR_LEN + 4).put(&sequence.to_ne_bytes());
        assert_eq!(sendto(sender, frame, LEN, dst), LEN as isize);
    }

    let mut seen = [0; FANOUT_FRAMES];
    let first_count = drain_fanout(m, first, magic, &mut seen);
    let second_count = drain_fanout(m, second, magic, &mut seen);
    // Fanout must not broadcast or drop.
    assert_eq!(
        first_count + second_count,
        FANOUT_FRAMES,
        "first={first_count} second={second_count}"
    );
    assert_eq!(first_count, FANOUT_FRAMES / 2);
    assert_eq!(second_count, FANOUT_FRAMES / 2);
    for (sequence, &times) in seen.iter().enumerate() {
        assert_eq!(times, 1, "sequence={sequence}");
    }
    close(sender);
    close(second);
    close(first);
}

pub fn main() {
    // In an installed DragonOS a script has done this before the test starts.
    if cfg!(miri) {
        init::dragonos_network();
    }
    // Each test gets the same memory anew.
    let m = User::new(0x8000);
    raw_sendto_and_sendmsg(m);
    sendmsg_iovec_gather(m);
    recvfrom_returns_data_and_sockaddr_ll(m);
    recvmsg_iovec_scatter(m);
    dgram_send_returns_layer3_payload_len(m);
    dgram_ipv4_broadcast_builds_linux_compatible_ethernet_frame(m);
    dgram_ipv4_recvmsg_reports_linux_compatible_auxdata(m);
    dgram_receives_header_only_frame_without_filter(m);
    wildcard_recvmsg_trunc_and_auxdata(m);
    peek_does_not_consume_frame(m);
    veth_accepts_full_mtu_vlan_frame(m);
    outgoing_raw_filter_preserves_inline_vlan_header(m);
    receive_buffer_size_controls_queued_bytes(m);
    classic_filter_snaplen_and_runtime_errors_are_fail_closed(m);
    filter_replacement_preserves_receive_state(m);
    fanout_lb_delivers_exactly_one_copy_per_frame(m);
    exit_group(0)
}
