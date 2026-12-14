#!/usr/bin/env bash
# Route guest IPv4 TCP and DNS through the policy relay. Deny direct egress.
set -euo pipefail

relay_uid="$(id -u dictator-egress)"
tcp_port="${DICTATOR_LIBERATED_TCP_RELAY_PORT:-3129}"
dns_port="${DICTATOR_LIBERATED_DNS_PROXY_PORT:-5353}"

# Debian's relay uses IPv4 sockets. IPv6 loopback is local and external IPv6
# stays blocked until the relay can authorize and forward it.
nft -f - <<RULES
table inet dictator_liberated_egress
delete table inet dictator_liberated_egress
table inet dictator_liberated_egress {
  chain output {
    type nat hook output priority -100; policy accept;
    ip daddr 127.0.0.0/8 return
    ip6 daddr ::1 return
    meta skuid ${relay_uid} return
    meta nfproto ipv4 tcp dport != 53 redirect to :${tcp_port}
    meta nfproto ipv4 udp dport 53 redirect to :${dns_port}
  }

  chain filter_output {
    type filter hook output priority 0; policy drop;
    oifname "lo" accept
    ct status dnat ip daddr 127.0.0.1 tcp dport ${tcp_port} accept
    ct status dnat ip daddr 127.0.0.1 udp dport ${dns_port} accept
    ct direction reply ct state established accept
    ip daddr { 10.0.2.2, 255.255.255.255 } udp sport 68 udp dport 67 accept
    meta nfproto ipv4 meta skuid ${relay_uid} accept
  }
}
RULES
