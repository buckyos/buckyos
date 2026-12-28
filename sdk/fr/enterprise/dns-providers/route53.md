<!-- source: sdk/zh_CN/enterprise/dns-providers/route53.md blob: 15baf618dde033e56ace31cf157d8f93e0407482 -->
# AWS Route 53

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. La politique est écrite sur le modèle des exemples officiels et n’a pas été essayée sur AWS.

## Conditions et coût

- Le domaine a une zone hébergée publique (Public hosted zone) dans Route 53.
- Les zones hébergées et les requêtes sont facturées aux tarifs d’AWS ; voir les [tarifs](https://aws.amazon.com/route53/pricing/).
- Les ARN de la politique commencent par `arn:aws:` : elle ne s’applique qu’aux régions mondiales d’AWS, pas aux régions Chine ni à GovCloud.

## Étapes

1. Ouvrez « Hosted zones » dans Route 53, cliquez sur votre domaine et notez le Hosted zone ID (il commence par `Z`).
2. Ouvrez [IAM](https://console.aws.amazon.com/iam/), cliquez à gauche sur « Policies » > « Create policy », choisissez « JSON » et collez la politique ci-dessous. Remplacez `Z0123456789EXAMPLE` et `home.example.com` par vos valeurs, cliquez sur « Next », donnez un nom à la politique et cliquez sur « Create policy ».
3. Cliquez sur « Users » > « Create user ». N’activez pas l’accès à la console ; pour les autorisations, choisissez d’attacher directement des politiques et cochez celle que vous venez de créer.
4. Ouvrez cet utilisateur et cliquez sur « Security credentials » > « Create access key ». Choisissez « Other » comme cas d’usage, puis cliquez sur « Next » > « Create access key ».
5. Copiez l’Access key ID et la Secret access key. Cette dernière n’est affichée qu’une fois.

Les noms des boutons de l’étape 3 n’ont pas été vérifiés un par un.

### Politique IAM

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

- `\\052` est la façon d’écrire le caractère générique `*` dans cette condition ; on ne peut pas écrire `*` directement. Tous les noms sont en minuscules, sans point final.
- Le nœud n’appelle que `ListHostedZonesByName`, `ListResourceRecordSets` et `ChangeResourceRecordSets`. Si vous saisissez le Hosted zone ID sur la page d’activation, vous pouvez supprimer le bloc `FindHostedZone`.
- Si vous changez de domaine plus tard, cette politique doit être modifiée en même temps.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| ID de clé d’accès | L’Access key ID de l’étape 5 |
| Clé d’accès secrète | La Secret access key de l’étape 5 |
| ID de la zone hébergée | La valeur notée à l’étape 1. Facultatif |

## Autorisations recommandées

- N’utilisez pas l’access key de l’utilisateur root.
- Utilisez la politique ci-dessus, pas AmazonRoute53FullAccess.
- N’ajoutez pas de condition `aws:SourceIp`.

## Révocation et remplacement

Chaque utilisateur peut avoir au plus deux access keys : vous pouvez créer la nouvelle avant de désactiver l’ancienne. Dans les « Security credentials » de l’utilisateur, cliquez sur « Actions » > « Deactivate » pour l’ancienne, puis sur « Delete » après avoir vérifié que tout fonctionne. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Restreindre les noms et les types d’enregistrements par des conditions](https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/specifying-conditions-route53.html)
- [Exemples de politiques IAM pour Route 53](https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/access-control-managing-permissions.html)
- [Créer des politiques en JSON](https://docs.aws.amazon.com/IAM/latest/UserGuide/access_policies_create-console.html)
- [Créer et désactiver des access keys](https://docs.aws.amazon.com/IAM/latest/UserGuide/access-key-self-managed.html)
