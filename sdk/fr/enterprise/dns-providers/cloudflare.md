<!-- source: sdk/zh_CN/enterprise/dns-providers/cloudflare.md blob: e1e51fc9f4baed13ac1ad27cd3bf63aa317cf2fb -->
# Cloudflare

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. Il n’existe pas d’environnement de test officiel. Le nom exact de la section « ressources » sur la page n’a pas été vérifié.

## Conditions et coût

- Le DNS du domaine est chez Cloudflare (les NS sont `*.ns.cloudflare.com`).
- La documentation officielle ne mentionne aucun frais supplémentaire pour les jetons d’API.
- Un domaine racine fonctionne aussi avec les modes d’accès qui demandent un CNAME, car Cloudflare aplatit le CNAME du domaine racine.

## Étapes

1. Ouvrez le [lien prérempli](https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys=%5B%7B%22key%22%3A%22dns%22%2C%22type%22%3A%22edit%22%7D%2C%7B%22key%22%3A%22zone%22%2C%22type%22%3A%22read%22%7D%5D&accountId=%2A&zoneId=all&name=BuckyOS%20DNS). Les deux autorisations sont déjà remplies : Zone > DNS > Edit et Zone > Zone > Read. C’est le lien qui figure sur la page d’activation.
2. Dans les ressources, remplacez « All zones » par le seul domaine que vous utiliserez.
3. Ne remplissez ni « Token expiration » ni « Client IP Address Filtering ».
4. Cliquez sur « Continue to summary », puis sur « Create Token ».
5. Copiez le jeton. Il n’est affiché qu’une fois.

Sans le lien prérempli : [My Profile > API Tokens](https://dash.cloudflare.com/profile/api-tokens) > « Create Token », choisissez le modèle « Edit zone DNS », puis ajoutez vous-même Zone > Zone > Read. La seule autorisation DNS du modèle ne suffit pas : le nœud doit retrouver le domaine par son nom, et l’API officielle `GET /zones` n’accepte que Zone Read.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| API Token | Le jeton copié ci-dessus. Pas la Global API Key |

## Autorisations recommandées

- Un seul domaine, et seulement les deux autorisations DNS Edit et Zone Read.
- Sur la page DNS, laissez les enregistrements utilisés par BuckyOS en « DNS uniquement » (nuage gris). S’ils passent par le proxy (nuage orange), la vérification échoue.

## Révocation et remplacement

Supprimez le jeton dans la liste [API Tokens](https://dash.cloudflare.com/profile/api-tokens). Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Créer un jeton d’API](https://developers.cloudflare.com/fundamentals/api/get-started/create-token/)
- [Format du lien prérempli](https://developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template/)
- [Autorisations requises par `GET /zones`](https://developers.cloudflare.com/api/resources/zones/methods/list/)
- [Restreindre l’utilisation des jetons](https://developers.cloudflare.com/fundamentals/api/how-to/restrict-tokens/)
