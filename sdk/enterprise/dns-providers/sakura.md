<!-- source: sdk/zh_CN/enterprise/dns-providers/sakura.md blob: 33528a6cbe99da077bbb7ed808e7c56e6cea4945 -->
# SAKURA Cloud (さくらのクラウド) DNS

Checked on 2026-11-22 against the official manual below. Not tried with a real account.

## Requirements and cost

- The domain has been added to "DNS" in SAKURA Cloud and delegated to the NS it gives you (`ns1.gslbN.sakura.ne.jp`, `ns2.gslbN.sakura.ne.jp`, where N is a number). A registration that is not delegated within a month may be deleted.
- Each DNS zone costs 44 yen per month (tax included). Queries are free.
- This is the DNS of "さくらのクラウド" (SAKURA Cloud), not the DNS that comes with さくらのドメイン.

## Steps

1. Sign in to the control panel, and click "APIキー" (API keys) on the left > "APIキーの作成" (create API key).
2. Choose "リソース操作" (resource operation) as the type, enter a name, set "アクセスレベル" (access level) to "設定編集" (edit settings), and leave "サービスへのアクセス権" (access to services) unticked.
3. Click "作成" (create), and note the アクセストークン (access token) and the アクセストークンシークレット (access token secret). The latter is shown only once.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Access token | Step 3 |
| Access token secret | Step 3 |

## Recommended permissions

- "設定編集" is the lowest level that can change DNS records. It cannot perform operations that change charges.
- The key works for the whole project. No option to limit it to one DNS zone was found.
- The manual says that control panel permissions have been unified into IAM policies, but API keys are still set by access level (アクセスレベル).

## Revoking and replacing

Open the key in the "APIキー" list and click "APIキーの削除" (delete API key). To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [APIキー](https://manual.sakura.ad.jp/cloud/api/apikey.html) (updated 2025-08-26)
- [アクセスレベル](https://manual.sakura.ad.jp/cloud/controlpanel/access-level.html)
- [DNS](https://manual.sakura.ad.jp/cloud/appliance/dns/index.html)
- [料金](https://cloud.sakura.ad.jp/products/dns/)
