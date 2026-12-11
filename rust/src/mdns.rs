use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::{watch, Notify};

use crate::state::PORT;

const MDNS_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS_PORT: u16 = 5353;
const HOST_FQDN: &str = "narzo.local.";
const SERVICE_TYPE: &str = "_ftp._tcp.local.";
const SERVICE_INSTANCE: &str = "1Share._ftp._tcp.local.";
const META_ENUM: &str = "_services._dns-sd._udp.local.";

const TYPE_A: u16 = 1;
const TYPE_PTR: u16 = 12;
const TYPE_TXT: u16 = 16;
const TYPE_AAAA: u16 = 28;
const TYPE_SRV: u16 = 33;
const TYPE_NSEC: u16 = 47;
const TYPE_ANY: u16 = 255;

const CLASS_IN: u16 = 1;
const CACHE_FLUSH: u16 = 0x8000;

/// Short TTL so Windows Dnscache never stays pinned to an old SoftAP IP after reconnect.
const UNIQUE_TTL_SECS: u32 = 15;
const SHARED_TTL_SECS: u32 = 45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdnsStatus {
    Stopped,
    Publishing,
    Ready,
    Error,
}

#[derive(Clone)]
pub struct MdnsController {
    target_tx: watch::Sender<Option<Ipv4Addr>>,
    wake: Arc<Notify>,
}

impl MdnsController {
    pub fn spawn(
        rt: &tokio::runtime::Handle,
        on_status: impl Fn(Ipv4Addr, MdnsStatus) + Send + Sync + 'static,
    ) -> Self {
        let (target_tx, target_rx) = watch::channel(None);
        let wake = Arc::new(Notify::new());
        let wake_clone = wake.clone();
        rt.spawn(run_mdns_loop(target_rx, wake_clone, Arc::new(on_status)));
        Self { target_tx, wake }
    }

    pub fn set_target(&self, ip: Option<Ipv4Addr>) {
        self.target_tx.send_if_modified(|target| {
            let changed = *target != ip;
            *target = ip;
            changed
        });
    }

    pub fn trigger_reannounce(&self) {
        self.wake.notify_one();
    }
}

async fn run_mdns_loop(
    mut target_rx: watch::Receiver<Option<Ipv4Addr>>,
    wake: Arc<Notify>,
    on_status: Arc<dyn Fn(Ipv4Addr, MdnsStatus) + Send + Sync>,
) {
    let mut active_ip: Option<Ipv4Addr> = None;
    let mut socket: Option<UdpSocket> = None;
    let mut burst_step: u8 = 0;
    let mut announce_at = tokio::time::Instant::now();
    let mut rebind = false;
    let mut desired = *target_rx.borrow_and_update();

    loop {
        if rebind || desired != active_ip {
            if desired != active_ip {
                if let (Some(old_ip), Some(sock)) = (active_ip, socket.as_ref()) {
                    let goodbye = build_announcement_packet(old_ip, 0, 0);
                    let _ = sock
                        .send_to(&goodbye, SocketAddr::V4(SocketAddrV4::new(MDNS_ADDR, MDNS_PORT)))
                        .await;
                }
            }
            rebind = false;
            socket = None;
            active_ip = desired;
            burst_step = 0;
        }

        let Some(ip) = active_ip else {
            tokio::select! {
                res = target_rx.changed() => {
                    if res.is_err() { break; }
                    desired = *target_rx.borrow_and_update();
                }
                _ = wake.notified() => {}
            }
            continue;
        };

        if socket.is_none() {
            on_status(ip, MdnsStatus::Publishing);
            match bind_mdns_socket(ip) {
                Ok(sock) => {
                    socket = Some(sock);
                    burst_step = 0;
                    announce_at = tokio::time::Instant::now();
                }
                Err(err) => {
                    log::warn!("mDNS bind failed on {ip}: {err}");
                    on_status(ip, MdnsStatus::Error);
                    tokio::select! {
                        res = target_rx.changed() => {
                            if res.is_err() { break; }
                            desired = *target_rx.borrow_and_update();
                        }
                        _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                    }
                    continue;
                }
            }
        }

        let sock = socket.as_ref().unwrap();
        let mut recv_buf = [0u8; 2048];
        tokio::select! {
            res = target_rx.changed() => {
                if res.is_err() { break; }
                desired = *target_rx.borrow_and_update();
                rebind = true;
            }
            _ = wake.notified() => {
                burst_step = 0;
                announce_at = tokio::time::Instant::now();
            }
            _ = tokio::time::sleep_until(announce_at) => {
                let next = match burst_step {
                    0 => Duration::from_millis(120),
                    1 => Duration::from_millis(350),
                    2 => Duration::from_millis(900),
                    _ => Duration::from_secs(10),
                };
                burst_step = (burst_step + 1).min(3);
                announce_at = tokio::time::Instant::now() + next;
                let packet = build_announcement_packet(ip, UNIQUE_TTL_SECS, SHARED_TTL_SECS);
                if sock.send_to(&packet, SocketAddr::V4(SocketAddrV4::new(MDNS_ADDR, MDNS_PORT))).await.is_ok() {
                    on_status(ip, MdnsStatus::Ready);
                } else {
                    log::warn!("mDNS send failed on {ip}, reopening socket");
                    socket = None;
                    on_status(ip, MdnsStatus::Error);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
            recv_res = sock.recv_from(&mut recv_buf) => {
                match recv_res {
                    Ok((len, src)) => {
                        handle_query(sock, ip, &recv_buf[..len], src).await;
                    }
                    Err(err) => {
                        log::warn!("mDNS recv error on {ip}: {err}");
                        socket = None;
                        on_status(ip, MdnsStatus::Error);
                    }
                }
            }
        }
    }
}

fn bind_mdns_socket(iface_ip: Ipv4Addr) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    #[cfg(not(windows))]
    {
        let _ = sock.set_reuse_port(true);
    }
    sock.set_nonblocking(true)?;
    sock.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, MDNS_PORT).into())?;
    sock.join_multicast_v4(&MDNS_ADDR, &iface_ip)?;
    sock.set_multicast_if_v4(&iface_ip)?;
    sock.set_multicast_ttl_v4(255)?;
    sock.set_multicast_loop_v4(true)?;
    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock)
}

async fn handle_query(sock: &UdpSocket, ip: Ipv4Addr, packet: &[u8], src: SocketAddr) {
    let Some(parsed) = parse_mdns_queries(packet) else {
        return;
    };
    let mut want_a = false;
    let mut want_aaaa_nsec = false;
    let mut want_ptr_service = false;
    let mut want_ptr_meta = false;
    let mut want_srv_txt = false;
    let mut unicast_preferred = src.port() != MDNS_PORT;

    let mut matched_questions = Vec::new();
    for q in &parsed.questions {
        if q.unicast_response {
            unicast_preferred = true;
        }
        let qname = q.name.to_ascii_lowercase();
        let class_match = q.qclass == CLASS_IN || q.qclass == TYPE_ANY;
        if !class_match {
            continue;
        }
        if qname == HOST_FQDN {
            match q.qtype {
                TYPE_A => {
                    want_a = true;
                    matched_questions.push(q.clone());
                }
                TYPE_AAAA => {
                    want_aaaa_nsec = true;
                    matched_questions.push(q.clone());
                }
                TYPE_ANY => {
                    want_a = true;
                    want_aaaa_nsec = true;
                    matched_questions.push(q.clone());
                }
                _ => {}
            }
        } else if qname == SERVICE_TYPE && (q.qtype == TYPE_PTR || q.qtype == TYPE_ANY) {
            want_ptr_service = true;
            want_srv_txt = true;
            want_a = true;
            matched_questions.push(q.clone());
        } else if qname == META_ENUM && (q.qtype == TYPE_PTR || q.qtype == TYPE_ANY) {
            want_ptr_meta = true;
            matched_questions.push(q.clone());
        } else if qname.eq_ignore_ascii_case(SERVICE_INSTANCE)
            && matches!(q.qtype, TYPE_SRV | TYPE_TXT | TYPE_ANY)
        {
            want_srv_txt = true;
            want_a = true;
            matched_questions.push(q.clone());
        }
    }

    if !want_a && !want_aaaa_nsec && !want_ptr_service && !want_ptr_meta && !want_srv_txt {
        return;
    }

    let legacy_unicast = src.port() != MDNS_PORT;
    let reply = build_response_packet(
        if legacy_unicast { parsed.tx_id } else { 0 },
        if legacy_unicast { &matched_questions } else { &[] },
        ip,
        !legacy_unicast,
        want_a,
        want_aaaa_nsec,
        want_ptr_service,
        want_ptr_meta,
        want_srv_txt,
        if legacy_unicast { 10 } else { UNIQUE_TTL_SECS },
        if legacy_unicast { 10 } else { SHARED_TTL_SECS },
    );

    if unicast_preferred {
        let _ = sock.send_to(&reply, src).await;
    }
    if !legacy_unicast {
        let mcast = SocketAddr::V4(SocketAddrV4::new(MDNS_ADDR, MDNS_PORT));
        let _ = sock.send_to(&reply, mcast).await;
    }
}

#[derive(Clone, Debug)]
struct DnsQuestion {
    name: String,
    qtype: u16,
    qclass: u16,
    unicast_response: bool,
}

struct ParsedPacket {
    tx_id: u16,
    questions: Vec<DnsQuestion>,
}

fn parse_mdns_queries(buf: &[u8]) -> Option<ParsedPacket> {
    if buf.len() < 12 {
        return None;
    }
    let tx_id = u16::from_be_bytes([buf[0], buf[1]]);
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    // Ignore responses (QR == 1)
    if (flags & 0x8000) != 0 {
        return None;
    }
    let qdcount = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let mut pos = 12;
    let mut questions = Vec::with_capacity(qdcount.min(16));
    for _ in 0..qdcount {
        let name = read_dns_name(buf, &mut pos)?;
        if pos + 4 > buf.len() {
            return None;
        }
        let qtype = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let raw_qclass = u16::from_be_bytes([buf[pos + 2], buf[pos + 3]]);
        pos += 4;
        questions.push(DnsQuestion {
            name,
            qtype,
            qclass: raw_qclass & 0x7FFF,
            unicast_response: (raw_qclass & 0x8000) != 0,
        });
    }
    Some(ParsedPacket { tx_id, questions })
}

fn read_dns_name(buf: &[u8], pos: &mut usize) -> Option<String> {
    let mut out = String::new();
    let mut cur = *pos;
    let mut jumped = false;
    let mut steps = 0usize;

    loop {
        if cur >= buf.len() || steps > 64 {
            return None;
        }
        steps += 1;
        let len = buf[cur];
        if len == 0 {
            cur += 1;
            if !jumped {
                *pos = cur;
            }
            break;
        }
        if (len & 0xC0) == 0xC0 {
            if cur + 1 >= buf.len() {
                return None;
            }
            let ptr = (((len as usize) & 0x3F) << 8) | (buf[cur + 1] as usize);
            if !jumped {
                *pos = cur + 2;
                jumped = true;
            }
            cur = ptr;
            continue;
        }
        let label_len = len as usize;
        cur += 1;
        if cur + label_len > buf.len() {
            return None;
        }
        let label = std::str::from_utf8(&buf[cur..cur + label_len]).ok()?;
        out.push_str(label);
        out.push('.');
        cur += label_len;
        if !jumped {
            *pos = cur;
        }
    }

    Some(out)
}

fn build_announcement_packet(ip: Ipv4Addr, unique_ttl: u32, shared_ttl: u32) -> Vec<u8> {
    build_response_packet(
        0,
        &[],
        ip,
        true,
        true,
        false,
        true,
        true,
        true,
        unique_ttl,
        shared_ttl,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_response_packet(
    tx_id: u16,
    questions: &[DnsQuestion],
    ip: Ipv4Addr,
    set_cache_flush: bool,
    include_a: bool,
    include_aaaa_nsec: bool,
    include_ptr_service: bool,
    include_ptr_meta: bool,
    include_srv_txt: bool,
    unique_ttl: u32,
    shared_ttl: u32,
) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(512);
    pkt.extend_from_slice(&tx_id.to_be_bytes());
    pkt.extend_from_slice(&0x8400u16.to_be_bytes()); // QR=1, AA=1
    pkt.extend_from_slice(&(questions.len() as u16).to_be_bytes());
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ANCOUNT placeholder
    pkt.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ARCOUNT placeholder

    for q in questions {
        write_dns_name(&mut pkt, &q.name);
        pkt.extend_from_slice(&q.qtype.to_be_bytes());
        pkt.extend_from_slice(&q.qclass.to_be_bytes());
    }

    let unique_class = if set_cache_flush {
        CLASS_IN | CACHE_FLUSH
    } else {
        CLASS_IN
    };

    let mut ancount: u16 = 0;
    let mut arcount: u16 = 0;

    if include_a {
        write_rr_a(&mut pkt, HOST_FQDN, unique_class, unique_ttl, ip);
        ancount += 1;
    }
    if include_aaaa_nsec {
        write_rr_nsec_a_only(&mut pkt, HOST_FQDN, unique_class, unique_ttl);
        ancount += 1;
    }
    if include_ptr_meta {
        write_rr_ptr(&mut pkt, META_ENUM, CLASS_IN, shared_ttl, SERVICE_TYPE);
        ancount += 1;
    }
    if include_ptr_service {
        write_rr_ptr(&mut pkt, SERVICE_TYPE, CLASS_IN, shared_ttl, SERVICE_INSTANCE);
        ancount += 1;
    }
    if include_srv_txt {
        write_rr_srv(&mut pkt, SERVICE_INSTANCE, unique_class, unique_ttl, PORT, HOST_FQDN);
        write_rr_txt(&mut pkt, SERVICE_INSTANCE, unique_class, unique_ttl, b"path=/");
        ancount += 2;
    }
    // If responding to AAAA only, include A in Additional section so Windows connects instantly.
    if include_aaaa_nsec && !include_a {
        write_rr_a(&mut pkt, HOST_FQDN, unique_class, unique_ttl, ip);
        arcount += 1;
    }

    pkt[6..8].copy_from_slice(&ancount.to_be_bytes());
    pkt[10..12].copy_from_slice(&arcount.to_be_bytes());
    pkt
}

fn write_dns_name(buf: &mut Vec<u8>, fqdn: &str) {
    let trimmed = fqdn.trim_end_matches('.');
    if !trimmed.is_empty() {
        for label in trimmed.split('.') {
            let bytes = label.as_bytes();
            let len = bytes.len().min(63);
            buf.push(len as u8);
            buf.extend_from_slice(&bytes[..len]);
        }
    }
    buf.push(0);
}

fn write_rr_header(buf: &mut Vec<u8>, name: &str, rtype: u16, rclass: u16, ttl: u32, rdlen: u16) {
    write_dns_name(buf, name);
    buf.extend_from_slice(&rtype.to_be_bytes());
    buf.extend_from_slice(&rclass.to_be_bytes());
    buf.extend_from_slice(&ttl.to_be_bytes());
    buf.extend_from_slice(&rdlen.to_be_bytes());
}

fn write_rr_a(buf: &mut Vec<u8>, name: &str, rclass: u16, ttl: u32, ip: Ipv4Addr) {
    write_rr_header(buf, name, TYPE_A, rclass, ttl, 4);
    buf.extend_from_slice(&ip.octets());
}

fn write_rr_ptr(buf: &mut Vec<u8>, name: &str, rclass: u16, ttl: u32, target: &str) {
    let mut rdata = Vec::with_capacity(target.len() + 2);
    write_dns_name(&mut rdata, target);
    write_rr_header(buf, name, TYPE_PTR, rclass, ttl, rdata.len() as u16);
    buf.extend_from_slice(&rdata);
}

fn write_rr_srv(
    buf: &mut Vec<u8>,
    name: &str,
    rclass: u16,
    ttl: u32,
    port: u16,
    target: &str,
) {
    let mut rdata = Vec::with_capacity(8 + target.len());
    rdata.extend_from_slice(&0u16.to_be_bytes()); // priority
    rdata.extend_from_slice(&0u16.to_be_bytes()); // weight
    rdata.extend_from_slice(&port.to_be_bytes());
    write_dns_name(&mut rdata, target);
    write_rr_header(buf, name, TYPE_SRV, rclass, ttl, rdata.len() as u16);
    buf.extend_from_slice(&rdata);
}

fn write_rr_txt(buf: &mut Vec<u8>, name: &str, rclass: u16, ttl: u32, entry: &[u8]) {
    let len = entry.len().min(255);
    write_rr_header(buf, name, TYPE_TXT, rclass, ttl, (len + 1) as u16);
    buf.push(len as u8);
    buf.extend_from_slice(&entry[..len]);
}

fn write_rr_nsec_a_only(buf: &mut Vec<u8>, name: &str, rclass: u16, ttl: u32) {
    // Next domain = narzo.local., type bitmap block 0, len 1, bit 1 set (0x40 => Type A = 1).
    let mut rdata = Vec::with_capacity(name.len() + 6);
    write_dns_name(&mut rdata, name);
    rdata.push(0); // block 0
    rdata.push(1); // bitmap length 1 byte
    rdata.push(0x40); // Type 1 (A)
    write_rr_header(buf, name, TYPE_NSEC, rclass, ttl, rdata.len() as u16);
    buf.extend_from_slice(&rdata);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_mdns_probe_query_format() {
        // Exact wire query from MdnsProbe.java
        let query: [u8; 29] = [
            0x21, 0x21, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
            5, b'n', b'a', b'r', b'z', b'o',
            5, b'l', b'o', b'c', b'a', b'l', 0,
            0, 1, 0, 1,
        ];
        let parsed = parse_mdns_queries(&query).unwrap();
        assert_eq!(parsed.tx_id, 0x2121);
        assert_eq!(parsed.questions.len(), 1);
        assert_eq!(parsed.questions[0].name, "narzo.local.");
        assert_eq!(parsed.questions[0].qtype, TYPE_A);

        let ip = Ipv4Addr::new(192, 168, 43, 1);
        let reply = build_response_packet(
            parsed.tx_id,
            &parsed.questions,
            ip,
            false,
            true,
            false,
            false,
            false,
            false,
            10,
            10,
        );
        assert_eq!(&reply[0..2], &[0x21, 0x21]);
        assert!((u16::from_be_bytes([reply[2], reply[3]]) & 0x8000) != 0);
        assert_eq!(&reply[reply.len() - 4..], &[192, 168, 43, 1]);
    }
}
