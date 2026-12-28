<!-- source: sdk/zh_CN/enterprise/dns-providers/dnspod.md blob: 167affe729f8dd47bcd516011645da53f0414365 -->
# Tencent Cloud DNSPod

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The page for creating a sub-user was not checked step by step. **Not checked:** whether a sub-user authorized for only one domain can list domains. The node calls `DescribeDomainList`, `DescribeRecordList`, `CreateRecord` and `DeleteRecord`; if the first one is denied, use QcloudDNSPodFullAccess instead for now.

## Requirements and cost

- The domain's DNS is in Tencent Cloud DNSPod (Cloud DNS). This uses Tencent Cloud API keys, not the old DNSPod Token.
- The official documentation does not mention any charge for the API.

## Steps

1. Open [Cloud Access Management](https://console.cloud.tencent.com/cam) > "User List", and create a sub-user with programmatic access. Do not give it any permissions yet.
2. Open the [DNSPod console](https://console.dnspod.cn/), click the domain > "Permission Management" > "CAM permission management" > "add sub-account", choose the sub-user you just created, and choose "Full Read/Write" as the permission.
3. Go back to "User List" and click this sub-user > "API Keys" > "Create Key".
4. Save the SecretId and the SecretKey. The SecretKey is shown only once.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| SecretId | Step 4 |
| SecretKey | Step 4 |

## Recommended permissions

- Do not use the main account's keys.
- The system policy QcloudDNSPodFullAccess covers all domains in the account. Where possible, grant only one domain as in step 2.

## Revoking and replacing

Each sub-user can have at most 2 keys. Create the new one first, then disable the old one. A key must be disabled before it can be deleted, and it cannot be recovered after deletion. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Managing sub-account access keys](https://cloud.tencent.com/document/product/598/37140)
- [Granting a sub-user one domain](https://www.tencentcloud.com/document/product/1295/76989)
- [CAM policies for DNSPod](https://www.tencentcloud.com/document/product/1295/76991)
