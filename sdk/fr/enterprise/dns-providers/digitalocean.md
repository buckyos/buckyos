<!-- source: sdk/zh_CN/enterprise/dns-providers/digitalocean.md blob: cfaac4555926c53a7bda2c80bba7398dab1810ac -->
# DigitalOcean

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. La documentation officielle ne liste pas les choix proposés sous « Expiration ».

## Conditions et coût

- Le DNS du domaine est chez DigitalOcean (Networking > Domains).
- Coût non vérifié.

## Étapes

1. Dans le panneau de contrôle, ouvrez « Account » > « API » et, dans l’onglet « Tokens », cliquez sur « Generate New Token ».
2. Saisissez un nom et choisissez sous « Expiration » la durée la plus longue.
3. Sous « Scopes », choisissez « Custom Scopes », trouvez domain et cochez `domain:create`, `domain:read`, `domain:update` et `domain:delete`.
4. Cliquez sur « Generate Token » et copiez le jeton. Il n’est affiché qu’une fois.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Personal access token | Le jeton copié ci-dessus |

## Autorisations recommandées

- N’accordez que les quatre autorisations de domain ; ne choisissez pas « Full Access ».
- Les autorisations ne descendent qu’à la catégorie « domain » : le jeton peut modifier tous les domaines du compte.

## Révocation et remplacement

Si vous avez choisi une durée, remplacez le jeton avant son expiration. Une fois expiré, le jeton disparaît du compte.

Dans l’onglet « Tokens », cliquez sur « … » > « Delete ». Les autorisations ne peuvent plus être modifiées après la création du jeton ; pour les changer, créez-en un nouveau. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Create a Personal Access Token](https://docs.digitalocean.com/reference/api/create-personal-access-token/)
- [Scopes](https://docs.digitalocean.com/reference/api/scopes/)
