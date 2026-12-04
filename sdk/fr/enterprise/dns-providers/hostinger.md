<!-- source: sdk/zh_CN/enterprise/dns-providers/hostinger.md blob: 022802e7b6a215f90a18ef5c33bc597684466981 -->
# Hostinger

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. La documentation officielle ne liste pas les durées de validité proposées.

## Conditions et coût

- Le DNS du domaine est chez Hostinger.
- Coût non vérifié.

## Étapes

1. Ouvrez [hpanel.hostinger.com/profile/api](https://hpanel.hostinger.com/profile/api) et cliquez sur « New ».
2. Saisissez un nom, choisissez la durée de validité la plus longue et cliquez sur « Generate ».
3. Copiez le jeton. Il n’est plus affiché après un rafraîchissement de la page.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| API token | Le jeton copié ci-dessus |

## Autorisations recommandées

Le jeton a les mêmes autorisations que l’utilisateur qui l’a créé ; il ne peut pas être limité au DNS ni à un seul domaine.

## Révocation et remplacement

Si le jeton a une durée de validité, remplacez-le avant son expiration. Supprimez le jeton sur la même page. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Présentation de l’API](https://docs.hostinger.com/api-reference/overview)
- [What is Hostinger API](https://www.hostinger.com/support/10840865-what-is-hostinger-api/)
