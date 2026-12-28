<!-- source: sdk/zh_CN/enterprise/dns-providers/netcup.md blob: 7929a6c339174a683244c74d11a29128ed6fb5d7 -->
# netcup

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The link on the activation page only goes to the Customer Control Panel home page.

## Requirements and cost

- The domain uses netcup's NS.
- netcup has two DNS systems, and the fields to fill in differ. In the [Customer Control Panel (CCP)](https://www.customercontrolpanel.de/), click the magnifying glass next to the domain under "Domains", and look at the tabs:

  | Tab | Which API | What to enter |
  | --- | --- | --- |
  | CloudDNS | netcup API | API Key only |
  | DNS | Legacy API | Customer number, Legacy API Key, Legacy API Password |

- The activation page detects the old DNS automatically from the NS. It cannot detect CloudDNS; choose netcup yourself.
- Cost not checked.

## Steps

### CloudDNS

1. Sign in to the CCP and open "Master Data" > "API".
2. Under "API Keys", click "Creating an API Key", enter a description (50 characters at most), tick the terms, and click "Confirm".
3. Copy the key under "API Keys".

### DNS (Legacy API)

1. Sign in to the CCP and open "Master Data" > "API".
2. Under "Legacy API Keys", click "Creating an API Key", tick the terms, and click "Confirm".
3. Click "Regenerating API Password", tick the terms, click "Confirm", and copy the password. It is shown only once, and you cannot set it yourself.
4. Note your Customer number.

## What to enter on the activation page

| Field | CloudDNS | DNS (Legacy API) |
| --- | --- | --- |
| Customer number (Legacy API only) | Leave empty | Your netcup customer number |
| API Key | The key from step 3 | The Legacy API Key from step 2 |
| Legacy API Password (Legacy API only) | Leave empty | The password from step 3 |

If the domain moves to CloudDNS later, switch to a CloudDNS API Key.

## Recommended permissions

- No option to limit the domains was found. Treat the key as able to manage all domains in the account.
- Each account has only one Legacy API Password. Regenerating it makes the password used by other programs invalid.

## Revoking and replacing

Both kinds of keys can be deleted one by one. The Legacy API Password can only be regenerated. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [netcup API (CloudDNS)](https://www.netcup.com/en/helpcenter/documentation/domain/netcup-api) (updated 2026-11-05)
- [Legacy API](https://www.netcup.com/en/helpcenter/documentation/domain/our-api)
