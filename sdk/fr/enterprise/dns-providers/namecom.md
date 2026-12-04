<!-- source: sdk/zh_CN/enterprise/dns-providers/namecom.md blob: c7bce2d108175496f28575dc3788a8791c043b61 -->
# Name.com

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. L’emplacement de la page de liste blanche d’IP n’a pas été vérifié.

## Conditions et coût

- Le domaine est chez Name.com et utilise ses NS.
- La documentation officielle ne mentionne aucun frais pour l’API.

## Étapes

1. Ouvrez « Account Settings » > « Security » > « API Tokens » et créez un jeton. Les jetons de test et de production sont distincts ; il vous faut celui de production (Production).
2. N’ajoutez pas de liste blanche d’IP.
3. Si la vérification en deux étapes est activée, activez « name.com API Access » en bas de la page « Security » ; sinon l’API renvoie Permission Denied.
4. Copiez le jeton.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Nom d’utilisateur | Votre nom d’utilisateur Name.com, qui n’est pas forcément votre adresse e-mail. N’ajoutez pas `-test` : il sert à l’environnement de test |
| API token | Le jeton copié ci-dessus |

## Autorisations recommandées

Aucune option pour limiter les domaines ou les autorisations n’a été trouvée ; le jeton peut agir sur tout le compte.

## Révocation et remplacement

Supprimez le jeton sur la page « API Tokens ». Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Getting Started](https://docs.name.com/guides/getting-started)
- [Environnement de test](https://docs.name.com/guides/testing-environment)
- [Utiliser l’API avec la vérification en deux étapes](https://www.name.com/support/articles/360007989433-using-api-with-two-step-authentication)
