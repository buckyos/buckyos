<!-- source: sdk/zh_CN/enterprise/custom-cert.md blob: a7bb441b99ed6d6dc09e64dde3e159231e74ea5c -->
# Custom certificates

When a Zone uses your own domain, the HTTPS certificate can be issued by the system automatically, or you can upload your own. This article is for administrators who upload a certificate: when you need a custom certificate, which names it must cover, which kind to buy, the format requirements, how to upload and replace it, and common errors when uploading. The examples below use the Zone domain `home.example.com`.

## When you need a custom certificate

If you activated with the subdomain provided by SN (`<username>.web3.buckyos.ai`), the system handles the certificate; you do not need to upload one and cannot. A Zone activated offline from the command line without SN does not go through this domain hosting: its ZoneGateway (the Zone's external entry point) does not provide HTTPS, and you cannot upload a certificate here either. See "Offline activation without SN" in the [Enterprise deployment guide](deploy.md).

If you chose your own domain on the activation page, the certificate has two possible sources:

- Issued and renewed automatically: the node requests a free certificate from Let's Encrypt and renews it before it expires. Available when DNS is set to "Managed by SN" or "DNS API".
- Upload my own certificate: you buy the certificate from a CA or have it issued, and the system only checks and uses it.

You need to upload your own certificate in these cases:

- DNS is set to "Manual". The node cannot write the DNS records used for certificate validation itself, so this mode only allows uploading a certificate.
- Your organization requires certificates from a specific CA, for example an OV certificate.
- The domain's CAA records do not allow Let's Encrypt to issue certificates, and you cannot change the CAA records.
- The Zone is only used on an internal network, and the certificate comes from your organization's own private CA. This case has several limitations; see "Self-signed certificates and private CAs" below.

In other cases, automatic issuance is recommended. The system does not renew an uploaded certificate or remind you about it; once it expires, browsers can no longer open this Zone. And the maximum validity of public CA certificates is shrinking year by year, so you will have to replace it by hand more and more often.

## The two names the certificate must cover

The certificate's Subject Alternative Name (SAN) must contain both:

- `home.example.com`
- `*.home.example.com`

The apps, system entry points and nodes in a Zone all use first-level subdomains of the Zone domain, and their number grows as apps are installed. So the second name must be the wildcard name `*.home.example.com`; listing the subdomains one by one does not work. The check only looks at the SAN, not the CN. The two names can be in the same certificate or in two separate certificates.

| The certificate you have | Can it be used |
| --- | --- |
| The SAN contains `home.example.com` and `*.home.example.com` | Yes |
| `*.example.com`, while the Zone domain is `home.example.com` | No. It covers `home.example.com`, but not names below it such as `notes.home.example.com` |
| A single-domain certificate, for example `example.com` plus `www.example.com` | No. There is no wildcard name, so apps do not open |
| Only `*.home.example.com` | Not enough. A wildcard name does not include the domain itself: upload another certificate for `home.example.com`, or ask the CA to add it to the SAN |
| An EV certificate | No. Industry rules do not allow EV certificates to contain wildcard names |

## Which certificate to buy

- Buy a DV or OV wildcard certificate; either works. Do not buy EV.
- When ordering, make sure both names are in the SAN; do not enter only `*.home.example.com`. If the page does not make this clear, ask the CA whether `home.example.com` can be added as well.
- Key type: RSA with 2048 bits or more, or ECDSA P-256 or P-384. Do not use P-521; the system does not support it.

Under CA/B Forum rules, the maximum validity of certificates issued by public CAs is shrinking: 200 days from March 15, 2026, 100 days from March 15, 2027, and 47 days from March 15, 2029. Even if you buy a certificate "by the year", you have to get a new certificate from the CA before each one expires and replace it here.

## Requesting and downloading

1. Generate a private key and a certificate signing request (CSR) on your own computer. Do not send the private key to anyone:

   ```bash
   openssl req -new -newkey rsa:2048 -nodes \
     -keyout home.example.com.key -out home.example.com.csr \
     -subj "/CN=home.example.com" \
     -addext "subjectAltName=DNS:home.example.com,DNS:*.home.example.com"
   ```

   For ECDSA P-256, replace `-newkey rsa:2048` with `-newkey ec -pkeyopt ec_paramgen_curve:P-256`. You can also generate them with a tool on the CA's website; remember to keep the private key.
2. Submit the CSR to the CA and validate the domain as it requires.
3. Download the certificate and the intermediate certificates. PEM format (often labeled Nginx / Apache) and PFX format (often labeled Windows / IIS) both work.

Before uploading, check the names and the validity period:

```bash
openssl x509 -in home.example.com.crt -noout -issuer -dates -ext subjectAltName
```

## Format requirements

| Format | What to provide |
| --- | --- |
| PEM | The certificate, the intermediate certificates and the private key. In one file or several, or pasted as text, in any order |
| DER | Binary files of the certificate and the private key |
| PFX / P12 | One file, plus its password |

All files together must not exceed 1 MB.

A PEM private key must not have a password. If it has one, remove it first:

```bash
openssl pkey -in encrypted.key -out plain.key
```

If a PFX file cannot be read, convert it to PEM first. PFX files exported by older systems use old encryption algorithms; with OpenSSL 3, add `-legacy`:

```bash
openssl pkcs12 -in home.example.com.pfx -nodes -out home.example.com.pem
openssl pkcs12 -in home.example.com.pfx -nodes -legacy -out home.example.com.pem
```

## Uploading

- During activation: in the "Set up the domain" step of the activation page, choose "Use your own domain", choose "Upload my own certificate" for the certificate, select the files or paste the text, then click "Check certificate". A certificate that passes the checks is installed during activation.
- After activation: sign in to the Zone's desktop (Desktop, the BuckyOS desktop opened in a browser) as the Zone owner, open "Settings" > "Zone Config", click "Replace certificate" under "Domain and certificate", and confirm with your password. This button only appears when the certificate source is "Uploaded by you".

After the upload, the system checks each item:

| Check | If it fails |
| --- | --- |
| The files can be read, and the PFX password is correct | You cannot continue |
| The private key matches the certificate | You cannot continue |
| Covers `home.example.com` | You cannot continue |
| Covers `*.home.example.com` | You cannot continue |
| Within its validity period | Expired or not yet valid: you cannot continue, and the page shows the node's time; less than 30 days left: you can continue after confirming |
| Can be used for servers (has the server authentication usage) | You cannot continue |
| Not a CA certificate | You can continue after confirming |
| The certificate chain leads to a public CA | You can continue after confirming |
| The key type is supported | You cannot continue |

The public part of the certificate is stored on the node in `local/identity/home.example.com/` and `local/identity/_.home.example.com/`, and the private key in the directories of the same names under `security/`. They stay on the node only and are not uploaded anywhere else.

## Replacing before expiry

For an uploaded certificate, the system does not renew it, does not remind you, and does not replace it automatically. Before it expires:

1. Get a new certificate from the CA.
2. In "Settings" > "Zone Config" > "Domain and certificate", click "Replace certificate" and upload the new certificate.

The gateway reads the certificate files again every minute. After a replacement, new connections use the new certificate within 1 minute; no restart is needed.

If you later want to switch to automatic issuance, click "Change hosting" in the same place and choose "Issued and renewed automatically" as the certificate source. If DNS is "Manual", first change it to "Hosted by the SN" or "Automatic, through your DNS provider".

When you back up the Zone with `node_updater`, the certificate and the private key are included; see [Key data, backup and restore](backup-and-key-data.md). If you lose the certificate without a backup, you can only download it again from the CA or have it reissued.

## Common errors

The messages below are the ones Desktop shows when you replace a certificate. The activation page checks the same problems with slightly different wording.

| Message | Cause and fix |
| --- | --- |
| The private key is encrypted. | Remove the password with the `openssl pkey` command above, or use PFX and enter the password |
| There is no private key in what you provided. | Select the private key file together with the certificate |
| The private key belongs to another certificate. | Find the private key you generated with the CSR |
| A wildcard of the parent domain covers `<domain>`, but not names below it such as `notes.<domain>`. | You are using `*.example.com`. You need a certificate for `*.home.example.com`, or use the parent domain as the Zone domain |
| A wildcard name does not cover `<domain>` itself. | You only have `*.home.example.com`. Upload another certificate for `home.example.com`, or ask the CA to add it to the SAN |
| This is a single-domain certificate without a wildcard name, so apps would not open. | You need a wildcard certificate |
| The certificate has expired. / The certificate is not valid yet. | Check the node time shown on the page. If the time is wrong, first correct the server's system time |
| It does not lead to a public CA. | Usually the intermediate certificates are missing; upload the intermediate certificates from the CA as well. If the certificate comes from a private CA, see the next section |
| Use RSA with 2048 bits or more, or ECDSA P-256 or P-384. | The key type is not supported; use another certificate |
| The files are larger than 1 MB in total. | Upload only this certificate, its intermediate certificates and the private key |

With automatic issuance, if you are told that the CAA records do not allow Let's Encrypt to issue certificates, add a CAA `issue` record allowing `letsencrypt.org` to your DNS, or upload a certificate instead.

## Self-signed certificates and private CAs

Self-signed certificates and certificates issued by a private CA can also be uploaded. This suits testing and use on an internal network only. Only devices that trust this certificate (or this CA) can connect normally:

- Browsers and phones that do not have this CA installed show a security warning.
- Other Zones cannot verify this Zone and cannot resolve its `did:web` identity, so cross-Zone features do not work.
- The BuckyOS App cannot connect.
- The activation result page cannot check automatically whether the boot succeeded; you have to open the Zone's domain yourself to confirm.

## Implementation

- `../cyfs-gateway/src/components/cyfs-identity-cert/src/inspect.rs`: certificate checks, with each check item, the key types and the 30-day expiry warning
- `../cyfs-gateway/src/components/cyfs-gateway-lib/src/stack/tls_stack.rs`: the gateway periodically reads the certificate again (every 60 seconds)
- `src/kernel/node_daemon/src/domain/`: domain hosting modes and certificate sources; "Manual" only allows uploading a certificate; `MAX_CERTIFICATE_BYTES` in `service.rs` is the limit for the uploaded files in total
- `src/kernel/node_daemon/src/active_server.rs`: checking and installing the uploaded certificate during activation
- `src/kernel/node_active/src/components/domain/`: the domain and certificate screens of the activation page; their text is in `src/kernel/node_active/res/zh.json`
- `src/frame/desktop/src/app/settings/components/domain/`: replacing the certificate and changing hosting in "Domain and certificate" in Desktop; the text is in `src/frame/desktop/src/i18n/zone-domain.ts`
- `src/kernel/scheduler/src/system_config_agent.rs`: generates the gateway's ACME and TLS configuration according to the certificate source

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Key data in the system](<../../design/key data.md>)
