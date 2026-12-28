<!-- source: sdk/zh_CN/enterprise/dns-providers/godaddy.md blob: 97a5a386f7e6c9c6b76f18838ff9e96d9a3ae881 -->
# GoDaddy

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte.

## Conditions et coût

- Le DNS du domaine est chez GoDaddy.
- Le compte a au moins 1 domaine (depuis 2026-04 ; il en fallait 10 auparavant). L’annonce ne mentionne pas de frais ; elle autorise 20 000 requêtes par mois et 60 par seconde.
- L’ancienne API Key + Secret (sso-key) est marquée comme obsolète pour les API de domaines ; elle n’est pas utilisée ici.

## Étapes

1. Connectez-vous à [developer.godaddy.com/personal-access-token](https://developer.godaddy.com/personal-access-token) et cliquez sur « Generate Token ».
2. Saisissez un « Token Name » quelconque, par exemple BuckyOS.
3. Sous « Permissions », dépliez « Domains & DNS » et ne sélectionnez que `domains.domain:read` et `domains.dns:update`.
4. Réglez « Expires After » sur 1 year (choix possibles : 7, 30, 60 ou 90 jours, 1 an, ou une date au plus 1 an plus tard).
5. Cliquez sur « Create Token », puis sur « Copy Token » dans la fenêtre qui s’ouvre. Le jeton n’est affiché qu’une fois.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Personal Access Token | Le jeton copié ci-dessus |

## Autorisations recommandées

- Ne sélectionnez que les deux autorisations ci-dessus. Ne sélectionnez pas tout le groupe « Domains & DNS » : il comprend l’enregistrement et le transfert de domaines.
- Aucune option pour limiter le jeton à un seul domaine n’a été trouvée ; le jeton vaut pour tous les domaines du compte.

## Révocation et remplacement

Un jeton dure 1 an au plus. Remplacez-le avant son expiration, sinon le certificat ne pourra pas être renouvelé.

Sur la page [Personal Access Token](https://developer.godaddy.com/personal-access-token), cliquez sur « ⋯ » à droite du jeton > « Revoke » > « Revoke Token ». Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Créer et révoquer des jetons](https://developer.godaddy.com/docs/api-users/auth/how-to)
- [Modes d’authentification et liste des autorisations](https://developer.godaddy.com/docs/api-users/auth)
- [Annonce : l’API DNS fonctionne avec un seul domaine](https://www.godaddy.com/resources/news/godaddy-dns-api-now-works-with-a-single-domain)
