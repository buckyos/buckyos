<!-- source: sdk/zh_CN/enterprise/dns-providers/google_cloud.md blob: a9aa1c9209a36fe3cc4a0cc8d23e2b31e4c28cac -->
# Google Cloud DNS

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. La méthode pour restreindre les autorisations n’a pas été essayée.

La page d’activation reconnaît le service DNS d’après les NS : `ns-cloud-*.googledomains.com` est reconnu comme Google Cloud DNS. Les domaines de l’ancien Google Domains (aujourd’hui Squarespace) peuvent aussi utiliser de tels NS ; si la reconnaissance se trompe, choisissez vous-même le service.

## Conditions et coût

- Le domaine a une zone gérée (managed zone) publique dans Cloud DNS.
- Cloud DNS facture par zone et par requête ; voir les [tarifs](https://cloud.google.com/dns/pricing).
- Les organisations créées le 2024-05-03 ou après n’autorisent pas par défaut la création de clés de compte de service (règle d’administration `iam.disableServiceAccountKeyCreation`) ; un administrateur de l’organisation doit l’autoriser pour ce projet.

## Étapes

1. Dans le projet qui contient la zone DNS, ouvrez « IAM et administration » > « Comptes de service » et créez un compte de service.
2. Donnez-lui un rôle :
   - Méthode simple : accordez « DNS Administrator » (`roles/dns.admin`) sur le projet.
   - Méthode restreinte : accordez « DNS Reader » (`roles/dns.reader`) sur le projet, puis ouvrez cette zone dans Cloud DNS, ajoutez le compte de service comme compte principal dans « Autorisations sur les ressources » et choisissez le rôle DNS Administrator. Le nœud doit lister les zones sur le projet (`dns.managedZones.list`), et lire les enregistrements (`dns.resourceRecordSets.list`) et soumettre des modifications (`dns.changes.create` ainsi que la création, la modification et la suppression d’enregistrements) sur la zone ; le rôle en lecture seule sur le projet sert au premier de ces besoins.
3. Ouvrez ce compte de service, cliquez sur « Clés » > « Ajouter une clé » > « Créer une clé », choisissez JSON et cliquez sur « Créer ». Le fichier est téléchargé automatiquement et ne pourra plus l’être ensuite.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Clé de compte de service (JSON) | Tout le contenu du fichier téléchargé |
| ID du projet | Facultatif ; le `project_id` du fichier est utilisé |

## Autorisations recommandées

Créez un compte de service dédié à cet usage ; n’utilisez pas le compte de service par défaut.

## Révocation et remplacement

Supprimez la clé sur la page « Clés » du compte de service. Chaque compte de service peut avoir au plus 10 clés : vous pouvez ajouter la nouvelle avant de supprimer l’ancienne. Par défaut, les clés n’expirent pas ; des règles d’administration peuvent les limiter. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Créer et supprimer des clés de compte de service](https://docs.cloud.google.com/iam/docs/keys-create-delete)
- [Créer des comptes de service](https://docs.cloud.google.com/iam/docs/service-accounts-create)
- [IAM pour une zone individuelle](https://docs.cloud.google.com/dns/docs/zones/iam-per-resource-zones)
- [Autorisations de Cloud DNS](https://docs.cloud.google.com/dns/docs/access-control)
