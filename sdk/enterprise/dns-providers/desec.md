<!-- source: sdk/zh_CN/enterprise/dns-providers/desec.md blob: 2d8db457483059161863e58eaf256b07d8a113c7 -->
# deSEC

Checked on 2026-11-22 against the official documentation and the public source code of the web interface. Not tried with a real account.

## Requirements and cost

- The domain has been added to [desec.io](https://desec.io), and its NS are `ns1.desec.io` and `ns2.desec.org`.
- Signing up is free.
- deSEC signs the domain with DNSSEC. To enable DNSSEC, enter the DS records it gives you at your registrar.

## Steps

1. Sign in to desec.io and open "Token Management".
2. Create a new token (Generate New Token), enter a name, and leave "Can create domains" and "Can delete domains" off.
3. In the advanced settings, leave "Can manage tokens" off, and leave "Maximum age", "Maximum unused period" and the client subnets empty.
4. After submitting, copy the token. It is shown only once.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Token | The token copied above |

## Recommended permissions

A token created on the website can change the records of every domain in the account. To limit it to one domain, add policies to it through the API: first a default deny, then one that allows this domain.

```bash
# First: no writes by default
curl -X POST https://desec.io/api/v1/auth/tokens/<token id>/policies/rrsets/ \
  -H "Authorization: Token <token with token management permission>" -H "Content-Type: application/json" \
  -d '{"domain": null, "subname": null, "type": null}'
# Second: allow writes to example.com
curl -X POST https://desec.io/api/v1/auth/tokens/<token id>/policies/rrsets/ \
  -H "Authorization: Token <token with token management permission>" -H "Content-Type: application/json" \
  -d '{"domain": "example.com", "subname": null, "type": null, "perm_write": true}'
```

A token with these policies can still read all records in the account. The two commands are written from the fields in the official documentation and have not been tried.

## Revoking and replacing

Delete the token in "Token Management". To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Tokens and policies](https://desec.readthedocs.io/en/latest/auth/tokens.html)
- [Domains and minimum TTL](https://desec.readthedocs.io/en/latest/dns/domains.html)
