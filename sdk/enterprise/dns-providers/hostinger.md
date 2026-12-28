<!-- source: sdk/zh_CN/enterprise/dns-providers/hostinger.md blob: 022802e7b6a215f90a18ef5c33bc597684466981 -->
# Hostinger

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The official documentation does not list the expiration choices.

## Requirements and cost

- The domain's DNS is at Hostinger.
- Cost not checked.

## Steps

1. Open [hpanel.hostinger.com/profile/api](https://hpanel.hostinger.com/profile/api) and click "New".
2. Enter a name, choose the longest expiration, and click "Generate".
3. Copy the token. It is no longer shown after you refresh the page.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| API token | The token copied above |

## Recommended permissions

The token has the same permissions as the user who created it. It cannot be limited to DNS or to one domain.

## Revoking and replacing

If the token has an expiration, replace it before it expires. Delete the token on the same page. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [API overview](https://docs.hostinger.com/api-reference/overview)
- [What is Hostinger API](https://www.hostinger.com/support/10840865-what-is-hostinger-api/)
