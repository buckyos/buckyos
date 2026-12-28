<!-- source: sdk/zh_CN/enterprise/dns-providers/transip.md blob: 5350a24d600b6400c00214d639876e8977a06064 -->
# TransIP

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. L’endroit où supprimer une Key Pair n’a pas été vérifié.

## Conditions et coût

- Le domaine utilise les NS de TransIP.
- La documentation officielle ne mentionne aucun frais pour l’API.

## Étapes

1. Connectez-vous au [panneau de contrôle](https://www.transip.eu/cp/account/api/), cliquez sur l’avatar en haut à droite > « My account » > « API » et passez « Status » sur « On ».
2. Sous « Key Pairs », saisissez une étiquette, décochez « Whitelisted IP » et ajoutez la paire de clés.
3. Copiez la Private Key affichée, de `-----BEGIN PRIVATE KEY-----` à `-----END PRIVATE KEY-----`. Elle n’est affichée qu’une fois.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Nom du compte | Le nom de compte avec lequel vous vous connectez à TransIP |
| Clé privée (Private Key) | Tout le texte de l’étape 3 |

## Autorisations recommandées

Aucune option pour limiter une Key Pair à un domaine ou à la lecture seule n’a été trouvée. Elle peut agir sur tout le compte, y compris passer des commandes. Conservez-la en lieu sûr.

## Révocation et remplacement

Supprimez la Key Pair sur la même page. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Utiliser l’API REST de TransIP](https://www.transip.eu/knowledgebase/77-using-the-transip-rest-api)
- [Documentation de l’API REST](https://api.transip.nl/rest/docs.html)
