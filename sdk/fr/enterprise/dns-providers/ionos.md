<!-- source: sdk/zh_CN/enterprise/dns-providers/ionos.md blob: 226e50df20f72781439b917c6f206c9353835006 -->
# IONOS

Vérifié le 2026-11-22 d’après les textes en anglais et dans les autres langues des pages du portail développeur, sans essai avec un vrai compte. Il n’a pas été possible de vérifier si une clé peut être limitée à un seul domaine ; la page d’activation la signale comme valable pour tout le compte.

## Conditions et coût

- Le domaine relève d’un produit d’hébergement ou de domaine IONOS classique, et son DNS est géré par IONOS. Cloud DNS d’IONOS Cloud (DCD) est un autre système et n’est pas concerné.
- La première fois, il faut activer la fonction API, soumise à des conditions propres. Coût non vérifié.
- Le portail est séparé par pays : `.com`, `.ca`, `.co.uk`, `.de`, `.es`, `.fr`, `.it`, `.mx`. Utilisez le site du pays de votre compte.

## Étapes

1. Activez l’API sur [my.ionos.com/shop/product/ionos-api](https://my.ionos.com/shop/product/ionos-api) (remplacez le domaine par celui de votre pays).
2. Ouvrez [developer.hosting.ionos.com/keys](https://developer.hosting.ionos.com/keys), cliquez sur « Create New Key », saisissez un nom et cliquez sur « Continue ».
3. Copiez le Public Prefix et le Secret. Le Secret n’est affiché qu’une fois.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Clé API (préfixe.secret) | `Public Prefix.Secret` : les deux parties reliées par un point |

## Autorisations recommandées

Aucune option pour limiter les autorisations ou les domaines n’a été vue lors de la création ; considérez que la clé peut agir sur tous les domaines du compte et conservez-la en lieu sûr.

## Révocation et remplacement

Cliquez sur « Revoke » sur la page [API Keys](https://developer.hosting.ionos.com/keys). Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Getting Started](https://developer.hosting.ionos.com/docs/getstarted)
- [DNS API](https://developer.hosting.ionos.com/docs/dns)
- [IONOS Developer APIs](https://www.ionos.com/help/hosting/ionos-apis/ionos-developer-apis/)
