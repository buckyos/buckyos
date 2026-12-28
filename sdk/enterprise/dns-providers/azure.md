<!-- source: sdk/zh_CN/enterprise/dns-providers/azure.md blob: 66c1abe48ac90a7e498cfdbfc8bdd4cde3703831 -->
# Azure DNS

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The link on the activation page only goes to the Microsoft Entra admin center home page.

## Requirements and cost

- The domain has a public zone in Azure DNS.
- Only the Azure global cloud is supported, not the China or US Government clouds.
- Charged per zone and per query; see [pricing](https://azure.microsoft.com/pricing/details/dns/).
- You need to be able to register applications and to assign roles on the DNS zone.

## Steps

1. Open the [Microsoft Entra admin center](https://entra.microsoft.com) > "Entra ID" > "App registrations", click "New registration", choose accounts in this organizational directory only as the account type, and register.
2. On the app's overview page, copy the "Directory (tenant) ID" and the "Application (client) ID".
3. Open "Certificates & secrets" > "Client secrets" > "New client secret", and choose the longest expiration, 24 months at most.
4. Copy the "Value". It cannot be viewed again after you leave the page. Do not copy the "Secret ID".
5. In the [Azure portal](https://portal.azure.com), open your DNS zone > "Access control (IAM)" > "Add" > "Add role assignment". Choose the "DNS Zone Contributor" role, and search the members for the name of the app you just registered.
6. On the DNS zone's overview page, copy the subscription ID and the resource group.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Directory (tenant) ID | Step 2 |
| Application (client) ID | Step 2 |
| Client secret value | Step 4 |
| Subscription ID | Step 6 |
| Resource group | Step 6 |

## Recommended permissions

Assign the role on the single DNS zone, not on the subscription.

## Revoking and replacing

A client secret lasts 24 months at most. Replace it before it expires, or the certificate cannot be renewed. An app can have several secrets at the same time: add the new one first, then delete the old one. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Protect DNS zones and records (role assignments)](https://learn.microsoft.com/zh-cn/azure/dns/dns-protect-zones-recordsets)
- [Register an app and a service principal](https://learn.microsoft.com/zh-cn/entra/identity-platform/howto-create-service-principal-portal)
- [Add a client secret](https://learn.microsoft.com/zh-cn/entra/identity-platform/how-to-add-credentials)
