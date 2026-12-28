<!-- source: sdk/zh_CN/enterprise/dns-providers/alidns.md blob: ebf56bb4f6b26353c98cb9eb6629e943914ee924 -->
# Alibaba Cloud DNS

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The policy is written the way the official examples are written; it has not been tried.

## Requirements and cost

- The domain's DNS is in Alibaba Cloud DNS.
- The official documentation does not mention any charge for the API.

## Steps

1. Open the [RAM console](https://ram.console.aliyun.com/) > "Permissions" > "Policies" > "Create Policy", use the JSON editor, and paste the policy below. Replace `<account ID>` and `example.com` with your own values.
2. Open "Identities" > "Users" > "Create User", and choose "Permanent AccessKey" as the access mode.
3. Save the AccessKey ID and the AccessKey Secret. The Secret is shown only once. Do not configure a network access restriction policy.
4. Grant this user the policy from step 1.

The button names in steps 1 and 4 were not checked one by one.

### Policy

```json
{
  "Version": "1",
  "Statement": [
    {
      "Effect": "Allow",
      "Action": ["alidns:DescribeDomains"],
      "Resource": ["*"]
    },
    {
      "Effect": "Allow",
      "Action": [
        "alidns:DescribeDomainRecords",
        "alidns:AddDomainRecord",
        "alidns:DeleteDomainRecord"
      ],
      "Resource": ["acs:alidns:*:<account ID>:domain/example.com"]
    }
  ]
}
```

- These are the four API operations the node calls. `DescribeDomains` cannot be limited to a domain and has to use `*`; it can only list domains.
- Authorization goes down to the domain at most. It cannot be limited to individual records.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| AccessKey ID | Step 3 |
| AccessKey Secret | Step 3 |

## Recommended permissions

- Do not use the main account's AccessKey.
- If you do not want to write a policy, you can use the system policy AliyunDNSFullAccess. It can change all domains.
- If a maximum idle time is set for AccessKeys, it must not be shorter than the certificate renewal interval.

## Revoking and replacing

Each RAM user can have at most 2 AccessKeys. Create the new one first, then disable the old one. An AccessKey must be disabled before it can be deleted. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Alibaba Cloud DNS custom policy reference](https://help.aliyun.com/zh/dns/alibaba-cloud-dns-custom-permission-policy-reference-dns)
- [Alibaba Cloud DNS authorization information](https://help.aliyun.com/zh/dns/api-alidns-2015-01-09-ram)
- [Create a RAM user](https://help.aliyun.com/zh/ram/user-guide/create-a-ram-user)
- [Create an AccessKey](https://help.aliyun.com/zh/ram/user-guide/create-an-accesskey-pair)
