<!-- source: sdk/zh_CN/enterprise/dns-providers/porkbun.md blob: 97c0232bf30f408291b722d5ce08d9f10fb29332 -->
# Porkbun

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte.

## Conditions et coût

- Le domaine est chez Porkbun et utilise les NS de Porkbun.
- La documentation officielle ne mentionne aucun frais pour l’API.
- L’accès à l’API doit être activé pour chaque domaine séparément ; la clé seule ne suffit pas.

## Étapes

1. Une fois connecté, cliquez sur « ACCOUNT » > « API Access » en haut à droite.
2. Saisissez un titre, réglez « Permissions » sur « Manage, but no purchases », limitez les domaines au vôtre et laissez les adresses IP vides.
3. Cliquez sur « Create API Key » et copiez l’API Key et la Secret Key. La Secret Key n’est affichée qu’une fois.
4. Cliquez sur « ACCOUNT » > « Domain Management », cliquez sur « Details » à droite du domaine et activez « API Access ».

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| API Key | L’API Key de l’étape 3. Une clé qui commence par `pk1_sb_` sert aux tests ; ne l’utilisez pas |
| Secret Key | La Secret Key de l’étape 3 |

## Autorisations recommandées

- Choisissez l’autorisation « Manage, but no purchases » et limitez la clé à votre domaine.
- Les autorisations peuvent être modifiées plus tard avec la roue dentée à côté de la clé.

## Révocation et remplacement

Supprimez la clé sur la page « API Access ». Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Getting started with the Porkbun API](https://kb.porkbun.com/article/190-getting-started-with-the-porkbun-api) (mis à jour le 2026-10-08)
- [Documentation de l’API](https://porkbun.com/api/json/v3/documentation)
