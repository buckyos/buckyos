<!-- source: sdk/zh_CN/enterprise/dns-providers/alidns.md blob: ebf56bb4f6b26353c98cb9eb6629e943914ee924 -->
# Alibaba Cloud DNS

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. La politique est écrite sur le modèle des exemples officiels et n’a pas été essayée.

## Conditions et coût

- Le DNS du domaine est chez Alibaba Cloud DNS.
- La documentation officielle ne mentionne aucun frais pour l’API.

## Étapes

1. Ouvrez la [console RAM](https://ram.console.aliyun.com/) > « Permissions » > « Policies » > « Create Policy », passez à l’éditeur JSON et collez la politique ci-dessous. Remplacez `<ID du compte>` et `example.com` par vos valeurs.
2. Ouvrez « Identities » > « Users » > « Create User » et choisissez « Permanent AccessKey » comme mode d’accès.
3. Enregistrez l’AccessKey ID et l’AccessKey Secret. Le Secret n’est affiché qu’une fois. Ne configurez pas de politique de restriction d’accès réseau.
4. Attribuez à cet utilisateur la politique de l’étape 1.

Les noms des boutons des étapes 1 et 4 n’ont pas été vérifiés un par un.

### Politique d’autorisation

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
      "Resource": ["acs:alidns:*:<ID du compte>:domain/example.com"]
    }
  ]
}
```

- Ce sont les quatre opérations d’API qu’appelle le nœud. `DescribeDomains` ne peut pas être limitée à un domaine et doit utiliser `*` ; elle ne permet que de lister les domaines.
- L’autorisation descend au plus jusqu’au domaine ; elle ne peut pas être limitée à un enregistrement.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| AccessKey ID | Étape 3 |
| AccessKey Secret | Étape 3 |

## Autorisations recommandées

- N’utilisez pas l’AccessKey du compte principal.
- Si vous ne voulez pas écrire de politique, vous pouvez utiliser la politique système AliyunDNSFullAccess ; elle permet de modifier tous les domaines.
- Si une durée d’inactivité maximale est définie pour les AccessKey, elle ne doit pas être plus courte que l’intervalle de renouvellement du certificat.

## Révocation et remplacement

Chaque utilisateur RAM peut avoir au plus 2 AccessKey : créez d’abord la nouvelle, puis désactivez l’ancienne. Une AccessKey doit être désactivée avant d’être supprimée. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Référence des politiques personnalisées d’Alibaba Cloud DNS](https://help.aliyun.com/zh/dns/alibaba-cloud-dns-custom-permission-policy-reference-dns)
- [Informations d’autorisation d’Alibaba Cloud DNS](https://help.aliyun.com/zh/dns/api-alidns-2015-01-09-ram)
- [Créer un utilisateur RAM](https://help.aliyun.com/zh/ram/user-guide/create-a-ram-user)
- [Créer une AccessKey](https://help.aliyun.com/zh/ram/user-guide/create-an-accesskey-pair)
