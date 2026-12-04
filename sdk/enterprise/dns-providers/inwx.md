<!-- source: sdk/zh_CN/enterprise/dns-providers/inwx.md blob: 0c151eefa1f7bdbb21b7668c252d57e2ec78ce0f -->
# INWX

**Not checked:** where sub-accounts are created, and the name of the DNS permission. Of the official help pages, only the effect of Mobile-TAN on the API was checked. Checked on 2026-11-22. Not tried with a real account. The link on the activation page only goes to the INWX home page.

## Requirements and cost

- The domain uses INWX's NS.
- Cost not checked. There is a free test system, ote.inwx.com.

## Steps

The INWX API uses the account's username and password. There is no separate token.

1. It is recommended to create a sub-account that can only manage DNS, without Mobile-TAN, used only for BuckyOS.
2. If you use the main account and it has Mobile-TAN on, the API also needs a one-time code, so you have to enter the Shared secret. It is shown only once, when Mobile-TAN is turned on. If you did not note it down, you can turn Mobile-TAN off and on again under "Settings" > "Access details" (not checked).
3. A one-time code can be used only once, and two logins must be 30 seconds apart. That is why a sub-account without Mobile-TAN is preferred.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Username | The sub-account's username |
| Password | The sub-account's password |
| Shared secret (Mobile-TAN) | Only if Mobile-TAN is on |

## Recommended permissions

The main account's password can do everything, including buying and selling domains. Do not enter the main account's password.

## Revoking and replacing

Change the sub-account's password, or delete the sub-account. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [API and test system](https://www.inwx.com/en/offer/api)
- [Mobile-TAN](https://kb.inwx.com/en-us/5-customer-details/70-what-is-the-mobile-tan-service-and-how-can-i-activate-it)
- The limits on sub-accounts and one-time codes come from a third party: [DNSControl's INWX documentation](https://github.com/StackExchange/dnscontrol/blob/main/documentation/provider/inwx.md)
