<!-- source: sdk/zh_CN/enterprise/dns-providers/azure.md blob: 66c1abe48ac90a7e498cfdbfc8bdd4cde3703831 -->
# Azure DNS

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. Le lien de la page d’activation ne mène qu’à la page d’accueil du centre d’administration Microsoft Entra.

## Conditions et coût

- Le domaine a une zone publique dans Azure DNS.
- Seul le cloud mondial Azure est pris en charge, pas les clouds Chine et US Government.
- Facturation par zone et par requête ; voir les [tarifs](https://azure.microsoft.com/pricing/details/dns/).
- Vous devez pouvoir inscrire des applications et attribuer des rôles sur la zone DNS.

## Étapes

1. Ouvrez le [centre d’administration Microsoft Entra](https://entra.microsoft.com) > « Entra ID » > « Inscriptions d’applications » (App registrations), cliquez sur « Nouvelle inscription » (New registration), choisissez comme type de compte les comptes de cet annuaire d’organisation uniquement, puis inscrivez l’application.
2. Sur la page de vue d’ensemble de l’application, copiez l’« ID de l’annuaire (locataire) » et l’« ID d’application (client) ».
3. Ouvrez « Certificats & secrets » (Certificates & secrets) > « Secrets client » > « Nouveau secret client » (New client secret) et choisissez la durée la plus longue, 24 mois au plus.
4. Copiez la « Valeur » (Value). Elle n’est plus visible une fois la page quittée. Ne copiez pas l’« ID du secret ».
5. Dans le [portail Azure](https://portal.azure.com), ouvrez votre zone DNS > « Contrôle d’accès (IAM) » > « Ajouter » > « Ajouter une attribution de rôle », choisissez le rôle « DNS Zone Contributor » et recherchez parmi les membres le nom de l’application que vous venez d’inscrire.
6. Sur la page de vue d’ensemble de la zone DNS, copiez l’ID d’abonnement et le groupe de ressources.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| ID de l’annuaire (locataire) | Étape 2 |
| ID d’application (client) | Étape 2 |
| Valeur du secret client | Étape 4 |
| ID d’abonnement | Étape 6 |
| Groupe de ressources | Étape 6 |

## Autorisations recommandées

Attribuez le rôle sur la seule zone DNS, pas sur l’abonnement.

## Révocation et remplacement

Un secret client dure 24 mois au plus. Remplacez-le avant son expiration, sinon le certificat ne pourra pas être renouvelé. Une application peut avoir plusieurs secrets à la fois : ajoutez d’abord le nouveau, puis supprimez l’ancien. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Protéger les zones et les enregistrements DNS (attributions de rôle)](https://learn.microsoft.com/zh-cn/azure/dns/dns-protect-zones-recordsets)
- [Inscrire une application et un principal de service](https://learn.microsoft.com/zh-cn/entra/identity-platform/howto-create-service-principal-portal)
- [Ajouter un secret client](https://learn.microsoft.com/zh-cn/entra/identity-platform/how-to-add-credentials)
