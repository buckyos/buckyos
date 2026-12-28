<!-- source: sdk/zh_CN/enterprise/dns-providers/route53.md blob: 15baf618dde033e56ace31cf157d8f93e0407482 -->
# AWS Route 53

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The policy is written the way the official examples are written; it has not been tried on AWS.

## Requirements and cost

- The domain has a public hosted zone in Route 53.
- Hosted zones and queries are charged at AWS prices; see [pricing](https://aws.amazon.com/route53/pricing/).
- The ARNs in the policy start with `arn:aws:`. This applies only to the AWS global regions, not to the China regions or GovCloud.

## Steps

1. Open "Hosted zones" in Route 53, click your domain, and note the Hosted zone ID (it starts with `Z`).
2. Open [IAM](https://console.aws.amazon.com/iam/), click "Policies" > "Create policy" on the left, choose "JSON", and paste the policy below. Replace `Z0123456789EXAMPLE` and `home.example.com` with your own values, click "Next", give the policy a name, and click "Create policy".
3. Click "Users" > "Create user". Do not enable console access. For permissions, choose to attach policies directly, and tick the policy you just created.
4. Open this user and click "Security credentials" > "Create access key". Choose "Other" as the use case, then click "Next" > "Create access key".
5. Copy the Access key ID and the Secret access key. The latter is shown only once.

The button names in step 3 were not checked one by one.

### IAM policy

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Sid": "FindHostedZone",
      "Effect": "Allow",
      "Action": "route53:ListHostedZonesByName",
      "Resource": "*"
    },
    {
      "Sid": "ReadRecords",
      "Effect": "Allow",
      "Action": "route53:ListResourceRecordSets",
      "Resource": "arn:aws:route53:::hostedzone/Z0123456789EXAMPLE"
    },
    {
      "Sid": "WriteBuckyOSRecords",
      "Effect": "Allow",
      "Action": "route53:ChangeResourceRecordSets",
      "Resource": "arn:aws:route53:::hostedzone/Z0123456789EXAMPLE",
      "Condition": {
        "ForAllValues:StringEquals": {
          "route53:ChangeResourceRecordSetsNormalizedRecordNames": [
            "home.example.com",
            "\\052.home.example.com",
            "_pkx.home.example.com",
            "_acme-challenge.home.example.com"
          ],
          "route53:ChangeResourceRecordSetsRecordTypes": ["A", "AAAA", "CNAME", "TXT"]
        }
      }
    }
  ]
}
```

- `\\052` is how the wildcard `*` is written in this condition. You cannot write `*` directly. All names are lower-case, with no trailing dot.
- The node calls only `ListHostedZonesByName`, `ListResourceRecordSets` and `ChangeResourceRecordSets`. If you enter the Hosted zone ID on the activation page, you can delete the `FindHostedZone` statement.
- If you change the domain later, this policy has to be changed with it.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Access key ID | The Access key ID from step 5 |
| Secret access key | The Secret access key from step 5 |
| Hosted zone ID | The value noted in step 1. Optional |

## Recommended permissions

- Do not use the root user's access key.
- Use the policy above, not AmazonRoute53FullAccess.
- Do not add an `aws:SourceIp` condition.

## Revoking and replacing

Each user can have at most two access keys, so you can create the new key before deactivating the old one. In the user's "Security credentials", click "Actions" > "Deactivate" for the old key, and "Delete" once you have confirmed that everything works. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Restricting record names and types with conditions](https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/specifying-conditions-route53.html)
- [IAM policy examples for Route 53](https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/access-control-managing-permissions.html)
- [Creating policies with JSON](https://docs.aws.amazon.com/IAM/latest/UserGuide/access_policies_create-console.html)
- [Creating and deactivating access keys](https://docs.aws.amazon.com/IAM/latest/UserGuide/access-key-self-managed.html)
