<!-- source: sdk/zh_CN/enterprise/dns-providers/gandi.md blob: 1a5a90d82a04f4cc40e41963f50d023022e8ae91 -->
# Gandi

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. Le nom d’autorisation « Manage domain name technical configurations » provient de la documentation du code de DNSControl ; la documentation officielle ne le mentionne pas. **Non vérifié.**

## Conditions et coût

- Le domaine utilise LiveDNS de Gandi.
- La documentation officielle ne mentionne aucun frais pour l’API.
- L’ancienne API Key est obsolète ; utilisez un Personal Access Token (PAT).

## Étapes

1. Une fois connecté, cliquez sur votre nom d’utilisateur en haut à droite > « Settings », trouvez « Personal Access tokens (PAT) », cliquez sur « View my personal access tokens », puis sur « Create a token ». Vous pouvez aussi ouvrir directement [admin.gandi.net/organizations/account/pat](https://admin.gandi.net/organizations/account/pat).
2. Choisissez l’organisation et saisissez un nom (sans accents ni caractères spéciaux).
3. Réglez « Expires in » sur 1 year (choix possibles : 7, 30, 60 ou 90 jours, ou 1 an).
4. Pour les ressources, choisissez « Restrict to selected products » et sélectionnez votre domaine.
5. Pour les autorisations, cochez « Manage domain name technical configurations ».
6. Cliquez sur « Create », puis sur « Copy ». Le jeton n’est affiché qu’une fois.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Personal Access Token | Le jeton copié ci-dessus |

## Autorisations recommandées

Ne sélectionnez que votre domaine et n’accordez que l’autorisation ci-dessus.

## Révocation et remplacement

Un jeton dure 1 an au plus. Remplacez-le avant son expiration, sinon le certificat ne pourra pas être renouvelé.

Cliquez sur l’icône de corbeille dans la liste « View my personal access tokens » ; le jeton cesse aussitôt de fonctionner. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Personal Access Token](https://docs.gandi.net/en/managing_an_organization/organizations/personal_access_token.html)
- [Authentification de l’API](https://api.gandi.net/docs/authentication)
