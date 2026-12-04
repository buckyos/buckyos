<!-- source: sdk/zh_CN/enterprise/dns-providers/ionos.md blob: 226e50df20f72781439b917c6f206c9353835006 -->
# IONOS

Checked on 2026-11-22 against the English and other-language text of the developer portal pages. Not tried with a real account. Whether a key can be limited to one domain could not be checked; the activation page shows it as account-wide.

## Requirements and cost

- The domain is in a regular IONOS hosting / domain product, and its DNS is managed by IONOS. Cloud DNS in IONOS Cloud (DCD) is a separate system and does not apply.
- The first time, you have to activate the API feature, which has its own terms. Cost not checked.
- The portal is split by country: `.com`, `.ca`, `.co.uk`, `.de`, `.es`, `.fr`, `.it`, `.mx`. Use the site of the country your account is in.

## Steps

1. Activate the API at [my.ionos.com/shop/product/ionos-api](https://my.ionos.com/shop/product/ionos-api) (use the domain of your country instead).
2. Open [developer.hosting.ionos.com/keys](https://developer.hosting.ionos.com/keys), click "Create New Key", enter a name, and click "Continue".
3. Copy the Public Prefix and the Secret. The Secret is shown only once.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| API Key (prefix.secret) | `Public Prefix.Secret`: the two parts joined with a period |

## Recommended permissions

No option to limit the permissions or the domains was seen when creating the key. Treat it as able to manage all domains in the account, and keep it safe.

## Revoking and replacing

Click "Revoke" on the [API Keys](https://developer.hosting.ionos.com/keys) page. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Getting Started](https://developer.hosting.ionos.com/docs/getstarted)
- [DNS API](https://developer.hosting.ionos.com/docs/dns)
- [IONOS Developer APIs](https://www.ionos.com/help/hosting/ionos-apis/ionos-developer-apis/)
