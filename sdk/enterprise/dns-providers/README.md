<!-- source: sdk/zh_CN/enterprise/dns-providers/README.md blob: a8c6fcefb1b523fbd779c5c6621869c3e0e3ab9f -->
# DNS API: how to get a token from each provider

If you activate with your own domain and choose "DNS API" for DNS, you need to create a token at your DNS provider. The node uses it to write DNS records and to issue and renew certificates. For the steps on the activation page, see the [Enterprise deployment guide](../deploy.md#the-four-steps-on-the-activation-page).

There is one page per provider. The fields you fill in on the activation page are named the same way as in each provider's console.

| Provider | Page | Can the token be limited to one domain | Does it expire |
| --- | --- | --- | --- |
| Cloudflare | [cloudflare.md](cloudflare.md) | Yes | Can be left unset |
| GoDaddy | [godaddy.md](godaddy.md) | Not found | 1 year at most |
| AWS Route 53 | [route53.md](route53.md) | Yes, down to record names | No |
| Porkbun | [porkbun.md](porkbun.md) | Yes | Not stated in the official docs |
| IONOS | [ionos.md](ionos.md) | Not found | Not stated in the official docs |
| OVHcloud | [ovh.md](ovh.md) | Yes | Can choose unlimited |
| Hetzner | [hetzner.md](hetzner.md) | No, whole project | Not stated in the official docs |
| Gandi | [gandi.md](gandi.md) | Yes | 1 year at most |
| DigitalOcean | [digitalocean.md](digitalocean.md) | No | Chosen at creation |
| Google Cloud DNS | [google_cloud.md](google_cloud.md) | Partly | Not by default |
| Azure DNS | [azure.md](azure.md) | Yes | 24 months at most |
| Name.com | [namecom.md](namecom.md) | Not found | Not stated in the official docs |
| Hostinger | [hostinger.md](hostinger.md) | No, same as your user | Chosen at creation |
| deSEC | [desec.md](desec.md) | Yes, set through the API | Can be left unset |
| INWX | [inwx.md](inwx.md) | Not checked | Uses the account password |
| netcup | [netcup.md](netcup.md) | Not found | Not stated in the official docs |
| TransIP | [transip.md](transip.md) | Not found | Not stated in the official docs |
| Alibaba Cloud | [alidns.md](alidns.md) | Yes | No |
| Tencent Cloud DNSPod | [dnspod.md](dnspod.md) | Yes | No |
| SAKURA Cloud (さくらのクラウド) | [sakura.md](sakura.md) | Not checked | Not stated in the official docs |

## Rules for all providers

- **Which records the node writes.** For the domain `home.example.com`, only these four names: `home.example.com`, `*.home.example.com`, `_pkx.home.example.com` and `_acme-challenge.home.example.com`. The types are A, AAAA, CNAME and TXT. No other records are touched. When an existing record has to be changed, it is listed first and waits for your confirmation.
- **Do not restrict the source IP.** The public address of a home broadband connection changes. With a restriction, the token suddenly stops working.
- **Do not set a short expiration.** The node uses this token for a long time to renew certificates. Where the token has to expire, choose the longest period and replace the token before it expires.
- **Do not use the account's master key.** Where the domain and the permissions can be limited, limit them as the page describes. Where a provider is marked "whole account" or "whole project", whoever has the token can also change other things in there.
- **Where the token is stored.** Only on the node itself, in `$BUCKYOS_ROOT/security/dns_credentials/`, with permissions 0600. It is not written into the system config, the logs or the activation files. The backup tool backs it up.
- **The node must be able to reach port 53 on the Internet.** The checks ask your domain's authoritative NS directly. Allow both UDP and TCP port 53.
- **The "experimental" mark.** For a provider marked "experimental" on the activation page, the code is written, but nobody has tested it with a real account yet.

## Root domain

When the domain is the whole domain you manage at the provider (for example `example.com`):

- Access mode "Fixed public IP" (`wan`): A / AAAA records are written. This works.
- Other access modes: a root domain usually cannot carry a CNAME. Use a subdomain instead, for example `home.example.com`. The exception is DNS at Cloudflare.

## Replace or revoke a token

1. Create a new token in the provider's console.
2. In Desktop, open "Settings" > "Zone Config", click "Replace token" under "Domain and certificate", and enter the new token. The Zone owner has to sign in and confirm with the password.
3. After the check passes, delete the old token in the provider's console.

When the token stops working or renewal fails, the system notifies the owner. If the certificate keeps failing to be issued, the system stops requesting it. After you fix the cause, click "Request again" in "Settings" > "Zone Config" > "Domain and certificate".

## Providers not supported

| Provider | Reason | What to do |
| --- | --- | --- |
| Namecheap | You first need a minimum number of domains or amount spent, and you must register an IPv4 whitelist; its API deletes records that are not submitted together | Use "Managed by SN" |
| Squarespace (formerly Google Domains) | No public DNS API | Use "Managed by SN" |
| お名前.com, ムームードメイン, Xserver ドメイン | No DNS API available to ordinary users | Use "Managed by SN" |

If you have your own certificate, you can also use "Manual"; see [Custom certificates](../custom-cert.md).

## Implementation

- `src/kernel/node_active/res/dns_providers/`: display names of each provider's fields on the activation page
- `src/kernel/node_daemon/src/domain/`: planning, writing and checking of DNS records; the token is stored in `security/dns_credentials/`
- `../cyfs-gateway/src/components/cyfs-dns-provider/`: the client for each provider's DNS API and the list of providers (`table.rs`)
- `src/frame/desktop/src/app/settings/components/domain/`: "Domain and certificate" in Desktop, with replacing the token and requesting again
