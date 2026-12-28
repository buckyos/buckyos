<!-- source: sdk/zh_CN/enterprise/dns-providers/dnspod.md blob: 167affe729f8dd47bcd516011645da53f0414365 -->
# Tencent Cloud DNSPod

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. La page de création d’un sous-utilisateur n’a pas été vérifiée étape par étape. **Non vérifié :** si un sous-utilisateur autorisé sur un seul domaine peut lister les domaines. Le nœud appelle `DescribeDomainList`, `DescribeRecordList`, `CreateRecord` et `DeleteRecord` ; si le premier appel est refusé, utilisez provisoirement QcloudDNSPodFullAccess.

## Conditions et coût

- Le DNS du domaine est chez Tencent Cloud DNSPod (Cloud DNS). On utilise les clés d’API de Tencent Cloud, pas l’ancien DNSPod Token.
- La documentation officielle ne mentionne aucun frais pour l’API.

## Étapes

1. Ouvrez [Cloud Access Management](https://console.cloud.tencent.com/cam) > « User List » et créez un sous-utilisateur avec accès par programme, sans lui donner d’autorisations pour l’instant.
2. Ouvrez la [console DNSPod](https://console.dnspod.cn/), cliquez sur le domaine > « Permission Management » > « CAM permission management » > « add sub-account », choisissez le sous-utilisateur que vous venez de créer et donnez-lui l’autorisation « Full Read/Write ».
3. Revenez à « User List » et cliquez sur ce sous-utilisateur > « API Keys » > « Create Key ».
4. Enregistrez le SecretId et la SecretKey. La SecretKey n’est affichée qu’une fois.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| SecretId | Étape 4 |
| SecretKey | Étape 4 |

## Autorisations recommandées

- N’utilisez pas les clés du compte principal.
- La politique système QcloudDNSPodFullAccess couvre tous les domaines du compte ; autant que possible, n’accordez qu’un seul domaine, comme à l’étape 2.

## Révocation et remplacement

Chaque sous-utilisateur peut avoir au plus 2 clés : créez d’abord la nouvelle, puis désactivez l’ancienne. Une clé doit être désactivée avant d’être supprimée, et elle ne peut pas être récupérée après suppression. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Gérer les clés d’accès des sous-comptes](https://cloud.tencent.com/document/product/598/37140)
- [Autoriser un sous-utilisateur sur un domaine](https://www.tencentcloud.com/document/product/1295/76989)
- [Politiques CAM de DNSPod](https://www.tencentcloud.com/document/product/1295/76991)
