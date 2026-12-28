<!-- source: sdk/zh_CN/enterprise/dns-providers/hetzner.md blob: 503ac2d01966202b28f2806544d9ec21c45ce35a -->
# Hetzner

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. Le lien de la page d’activation ne mène qu’à la page d’accueil de Hetzner Console.

## Conditions et coût

- La zone DNS du domaine se trouve dans un projet de Hetzner Console.
- L’ancienne DNS Console (dns.hetzner.com) et son API ont été fermées en 2026-05 ; les anciens jetons ne fonctionnent pas.
- Coût non vérifié.

## Étapes

1. Ouvrez [console.hetzner.com](https://console.hetzner.com/) et entrez dans le projet qui contient cette zone DNS.
2. Cliquez sur « Security » à gauche, puis sur « API tokens » en haut, puis sur « Generate API token ».
3. Saisissez une description, choisissez l’autorisation « Read & Write » et copiez le jeton une fois généré. Il n’est plus visible une fois la fenêtre fermée.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| API token | Le jeton copié ci-dessus |

## Autorisations recommandées

Le jeton peut agir sur tout le projet, serveurs compris. Placer la zone DNS dans un projet à part réduit sa portée.

## Révocation et remplacement

Supprimez le jeton sur la même page « API tokens ». Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Generating an API token](https://docs.hetzner.com/cloud/api/getting-started/generating-api-token/)
- [Changements liés à la migration vers Hetzner Console](https://docs.hetzner.com/networking/dns/migration-to-hetzner-console/features-and-differences/)
