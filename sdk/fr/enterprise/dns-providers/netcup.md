<!-- source: sdk/zh_CN/enterprise/dns-providers/netcup.md blob: 7929a6c339174a683244c74d11a29128ed6fb5d7 -->
# netcup

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. Le lien de la page d’activation ne mène qu’à la page d’accueil du Customer Control Panel.

## Conditions et coût

- Le domaine utilise les NS de netcup.
- netcup a deux systèmes DNS, et les champs à remplir diffèrent. Dans le [Customer Control Panel (CCP)](https://www.customercontrolpanel.de/), sous « Domains », cliquez sur la loupe à côté du domaine et regardez les onglets :

  | Onglet | API utilisée | À saisir |
  | --- | --- | --- |
  | CloudDNS | netcup API | API Key seulement |
  | DNS | Legacy API | Numéro de client, Legacy API Key, Legacy API Password |

- La page d’activation reconnaît automatiquement l’ancien DNS d’après les NS, mais pas CloudDNS : choisissez netcup vous-même.
- Coût non vérifié.

## Étapes

### CloudDNS

1. Connectez-vous au CCP et ouvrez « Master Data » > « API ».
2. Sous « API Keys », cliquez sur « Creating an API Key », saisissez une description (50 caractères au plus), cochez les conditions et cliquez sur « Confirm ».
3. Copiez la clé sous « API Keys ».

### DNS (Legacy API)

1. Connectez-vous au CCP et ouvrez « Master Data » > « API ».
2. Sous « Legacy API Keys », cliquez sur « Creating an API Key », cochez les conditions et cliquez sur « Confirm ».
3. Cliquez sur « Regenerating API Password », cochez les conditions, cliquez sur « Confirm » et copiez le mot de passe. Il n’est affiché qu’une fois, et vous ne pouvez pas le choisir vous-même.
4. Notez votre numéro de client (Customer number).

## À saisir sur la page d’activation

| Champ | CloudDNS | DNS (Legacy API) |
| --- | --- | --- |
| Numéro de client (Legacy API uniquement) | Laisser vide | Votre numéro de client netcup |
| API Key | La clé de l’étape 3 | La Legacy API Key de l’étape 2 |
| Legacy API Password (Legacy API uniquement) | Laisser vide | Le mot de passe de l’étape 3 |

Si le domaine passe plus tard à CloudDNS, il faut utiliser à la place une API Key de CloudDNS.

## Autorisations recommandées

- Aucune option pour limiter les domaines n’a été trouvée ; considérez que la clé peut agir sur tous les domaines du compte.
- Chaque compte n’a qu’un seul Legacy API Password. Le régénérer invalide le mot de passe utilisé par les autres programmes.

## Révocation et remplacement

Les deux types de clés peuvent être supprimés un par un. Le Legacy API Password ne peut qu’être régénéré. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [netcup API (CloudDNS)](https://www.netcup.com/en/helpcenter/documentation/domain/netcup-api) (mis à jour le 2026-11-05)
- [Legacy API](https://www.netcup.com/en/helpcenter/documentation/domain/our-api)
