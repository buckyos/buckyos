<!-- source: sdk/zh_CN/enterprise/custom-cert.md blob: a7bb441b99ed6d6dc09e64dde3e159231e74ea5c -->
# Certificats personnels

Quand une Zone utilise votre propre domaine, le certificat HTTPS peut être émis automatiquement par le système, ou vous pouvez envoyer le vôtre. Cet article s’adresse aux administrateurs qui envoient un certificat : quand il faut un certificat personnel, quels noms il doit couvrir, quel type acheter, les exigences de format, comment l’envoyer et le remplacer, et les erreurs courantes à l’envoi. Les exemples ci-dessous utilisent le domaine de Zone `home.example.com`.

## Quand faut-il un certificat personnel

Si vous avez activé avec le sous-domaine fourni par le SN (`<nom d’utilisateur>.web3.buckyos.ai`), le système s’occupe du certificat ; vous n’avez pas besoin d’en envoyer un et ne le pouvez pas. Une Zone activée hors ligne en ligne de commande, sans SN, ne passe pas par cet hébergement de domaine : son ZoneGateway (le point d’entrée externe de la Zone) ne fournit pas HTTPS, et vous ne pouvez pas non plus y envoyer de certificat. Voir « Activation hors ligne sans SN » dans le [Guide de déploiement en entreprise](deploy.md).

Si vous avez choisi votre propre domaine sur la page d’activation, le certificat a deux sources possibles :

- Émis et renouvelé automatiquement : le nœud demande un certificat gratuit à Let’s Encrypt et le renouvelle avant son expiration. Possible quand le DNS est réglé sur « Géré par le SN » ou « API DNS ».
- Envoyer mon certificat : vous achetez le certificat auprès d’une CA ou le faites émettre, et le système se contente de le vérifier et de l’utiliser.

Il faut envoyer votre propre certificat dans les cas suivants :

- Le DNS est réglé sur « Manuel ». Le nœud ne peut pas écrire lui-même les enregistrements DNS servant à valider le certificat ; ce mode ne permet donc que l’envoi d’un certificat.
- Votre organisation impose les certificats d’une CA précise, par exemple un certificat OV.
- Les enregistrements CAA du domaine n’autorisent pas Let’s Encrypt à émettre des certificats, et vous ne pouvez pas les modifier.
- La Zone n’est utilisée que sur un réseau interne, et le certificat vient de la CA privée de votre organisation. Ce cas comporte plusieurs limites ; voir « Certificats auto-signés et CA privées » plus bas.

Dans les autres cas, l’émission automatique est recommandée. Le système ne renouvelle pas un certificat envoyé et ne vous prévient pas ; une fois qu’il a expiré, les navigateurs ne peuvent plus ouvrir cette Zone. Et la durée de validité maximale des certificats des CA publiques raccourcit d’année en année : vous devrez le remplacer à la main de plus en plus souvent.

## Les deux noms que le certificat doit couvrir

Le Subject Alternative Name (SAN, nom alternatif du sujet) du certificat doit contenir à la fois :

- `home.example.com`
- `*.home.example.com`

Les applications, les points d’entrée du système et les nœuds d’une Zone utilisent tous des sous-domaines de premier niveau du domaine de la Zone, et leur nombre augmente à mesure que des applications sont installées. Le second nom doit donc être le nom générique `*.home.example.com` ; lister les sous-domaines un par un ne fonctionne pas. La vérification ne regarde que le SAN, pas le CN. Les deux noms peuvent figurer dans le même certificat ou dans deux certificats distincts.

| Le certificat dont vous disposez | Est-il utilisable |
| --- | --- |
| Le SAN contient `home.example.com` et `*.home.example.com` | Oui |
| `*.example.com`, alors que le domaine de la Zone est `home.example.com` | Non. Il couvre `home.example.com`, mais pas les noms en dessous comme `notes.home.example.com` |
| Un certificat pour un seul domaine, par exemple `example.com` plus `www.example.com` | Non. Il n’a pas de nom générique, et les applications ne s’ouvrent pas |
| Seulement `*.home.example.com` | Insuffisant. Un nom générique ne couvre pas le domaine lui-même : envoyez en plus un certificat pour `home.example.com`, ou demandez à la CA de l’ajouter au SAN |
| Un certificat EV | Non. Les règles du secteur n’autorisent pas les certificats EV à contenir des noms génériques |

## Quel certificat acheter

- Achetez un certificat générique (wildcard) DV ou OV ; les deux conviennent. N’achetez pas d’EV.
- À la commande, assurez-vous que les deux noms figurent dans le SAN ; ne saisissez pas seulement `*.home.example.com`. Si la page ne le dit pas clairement, demandez à la CA si `home.example.com` peut être ajouté aussi.
- Type de clé : RSA de 2048 bits ou plus, ou ECDSA P-256 ou P-384. N’utilisez pas P-521 : le système ne le prend pas en charge.

Selon les règles du CA/B Forum, la durée de validité maximale des certificats émis par les CA publiques raccourcit : 200 jours à partir du 15 mars 2026, 100 jours à partir du 15 mars 2027 et 47 jours à partir du 15 mars 2029. Même si vous achetez un certificat « à l’année », vous devez obtenir un nouveau certificat auprès de la CA avant l’expiration de chacun et venir le remplacer.

## Demande et téléchargement

1. Générez une clé privée et une demande de signature de certificat (CSR) sur votre propre ordinateur. N’envoyez la clé privée à personne :

   ```bash
   openssl req -new -newkey rsa:2048 -nodes \
     -keyout home.example.com.key -out home.example.com.csr \
     -subj "/CN=home.example.com" \
     -addext "subjectAltName=DNS:home.example.com,DNS:*.home.example.com"
   ```

   Pour ECDSA P-256, remplacez `-newkey rsa:2048` par `-newkey ec -pkeyopt ec_paramgen_curve:P-256`. Vous pouvez aussi les générer avec un outil sur le site de la CA ; pensez à conserver la clé privée.
2. Soumettez la CSR à la CA et validez le domaine comme elle le demande.
3. Téléchargez le certificat et les certificats intermédiaires. Le format PEM (souvent indiqué Nginx / Apache) et le format PFX (souvent indiqué Windows / IIS) conviennent tous deux.

Avant l’envoi, vérifiez les noms et la période de validité :

```bash
openssl x509 -in home.example.com.crt -noout -issuer -dates -ext subjectAltName
```

## Exigences de format

| Format | Ce qu’il faut fournir |
| --- | --- |
| PEM | Le certificat, les certificats intermédiaires et la clé privée. En un ou plusieurs fichiers, ou collés sous forme de texte, dans n’importe quel ordre |
| DER | Les fichiers binaires du certificat et de la clé privée |
| PFX / P12 | Un fichier, avec son mot de passe |

L’ensemble des fichiers ne doit pas dépasser 1 Mo.

Une clé privée PEM ne doit pas avoir de mot de passe. Si elle en a un, retirez-le d’abord :

```bash
openssl pkey -in encrypted.key -out plain.key
```

Si un fichier PFX ne peut pas être lu, convertissez-le d’abord en PEM. Les PFX exportés par d’anciens systèmes utilisent d’anciens algorithmes de chiffrement ; avec OpenSSL 3, ajoutez `-legacy` :

```bash
openssl pkcs12 -in home.example.com.pfx -nodes -out home.example.com.pem
openssl pkcs12 -in home.example.com.pfx -nodes -legacy -out home.example.com.pem
```

## Envoi

- Pendant l’activation : à l’étape « Configurer le domaine » de la page d’activation, choisissez « Utiliser votre propre domaine », puis « Envoyer mon certificat » pour le certificat, sélectionnez les fichiers ou collez le texte, et cliquez sur « Vérifier le certificat ». Un certificat qui passe les vérifications est installé lors de l’activation.
- Après l’activation : connectez-vous au bureau de la Zone (Desktop, le bureau BuckyOS ouvert dans un navigateur) en tant que propriétaire de la Zone, ouvrez « Paramètres » > « Configuration de la Zone », cliquez sur « Remplacer le certificat » dans « Domaine et certificat », et confirmez avec votre mot de passe. Ce bouton n’apparaît que si la source du certificat est « Envoyé par vous ».

Après l’envoi, le système vérifie chaque point :

| Vérification | En cas d’échec |
| --- | --- |
| Les fichiers sont lisibles et le mot de passe du PFX est correct | Impossible de continuer |
| La clé privée correspond au certificat | Impossible de continuer |
| Couvre `home.example.com` | Impossible de continuer |
| Couvre `*.home.example.com` | Impossible de continuer |
| Dans sa période de validité | Expiré ou pas encore valable : impossible de continuer, et la page affiche l’heure du nœud ; moins de 30 jours restants : possible de continuer après confirmation |
| Utilisable pour les serveurs (usage d’authentification serveur) | Impossible de continuer |
| N’est pas un certificat de CA | Possible de continuer après confirmation |
| La chaîne de certificats mène à une CA publique | Possible de continuer après confirmation |
| Le type de clé est pris en charge | Impossible de continuer |

La partie publique du certificat est conservée sur le nœud dans `local/identity/home.example.com/` et `local/identity/_.home.example.com/`, la clé privée dans les répertoires de même nom sous `security/`. Elles restent uniquement sur le nœud et ne sont envoyées nulle part ailleurs.

## Remplacer avant l’expiration

Pour un certificat envoyé, le système ne le renouvelle pas, ne vous prévient pas et ne le remplace pas automatiquement. Avant son expiration :

1. Obtenez un nouveau certificat auprès de la CA.
2. Dans « Paramètres » > « Configuration de la Zone » > « Domaine et certificat », cliquez sur « Remplacer le certificat » et envoyez le nouveau certificat.

La passerelle relit les fichiers de certificat chaque minute. Après un remplacement, les nouvelles connexions utilisent le nouveau certificat en moins d’une minute ; aucun redémarrage n’est nécessaire.

Si vous voulez plus tard passer à l’émission automatique, cliquez sur « Changer la gestion » au même endroit et choisissez « Émis et renouvelé automatiquement » comme source du certificat. Si le DNS est en « Manuel », passez-le d’abord à « Hébergé par le SN » ou à « Automatique, via votre fournisseur DNS ».

Quand vous sauvegardez la Zone avec `node_updater`, le certificat et la clé privée sont inclus ; voir [Données essentielles, sauvegarde et restauration](backup-and-key-data.md). Si vous perdez le certificat sans sauvegarde, vous ne pouvez que le télécharger de nouveau auprès de la CA ou le faire émettre à nouveau.

## Erreurs courantes

Les messages ci-dessous sont ceux qu’affiche Desktop quand vous remplacez un certificat. La page d’activation vérifie les mêmes problèmes, avec une formulation un peu différente.

| Message | Cause et solution |
| --- | --- |
| La clé privée est chiffrée. | Retirez le mot de passe avec la commande `openssl pkey` ci-dessus, ou utilisez un PFX et saisissez son mot de passe |
| Aucune clé privée dans ce que vous avez fourni. | Sélectionnez le fichier de la clé privée avec le certificat |
| La clé privée appartient à un autre certificat. | Retrouvez la clé privée générée avec la CSR |
| Un certificat générique du domaine parent couvre `<domaine>`, mais pas les noms en dessous comme `notes.<domaine>`. | Vous utilisez `*.example.com`. Il faut un certificat pour `*.home.example.com`, ou prendre le domaine parent comme domaine de la Zone |
| Un nom générique ne couvre pas `<domaine>` lui-même. | Vous n’avez que `*.home.example.com`. Envoyez en plus un certificat pour `home.example.com`, ou demandez à la CA de l’ajouter au SAN |
| C’est un certificat pour un seul domaine, sans nom générique : les applications ne s’ouvriraient pas. | Il faut un certificat générique |
| Le certificat a expiré. / Le certificat n’est pas encore valable. | Vérifiez l’heure du nœud affichée sur la page. Si elle est fausse, corrigez d’abord l’heure système du serveur |
| La chaîne ne mène pas à une autorité publique. | En général, les certificats intermédiaires manquent ; envoyez aussi les certificats intermédiaires fournis par la CA. Si le certificat vient d’une CA privée, voir la section suivante |
| Utilisez RSA 2048 bits ou plus, ou ECDSA P-256 ou P-384. | Le type de clé n’est pas pris en charge ; utilisez un autre certificat |
| Les fichiers dépassent 1 Mo au total. | N’envoyez que ce certificat, ses certificats intermédiaires et la clé privée |

Avec l’émission automatique, si l’on vous indique que les enregistrements CAA n’autorisent pas Let’s Encrypt à émettre des certificats, ajoutez dans votre DNS un enregistrement CAA `issue` autorisant `letsencrypt.org`, ou envoyez plutôt un certificat.

## Certificats auto-signés et CA privées

Les certificats auto-signés et ceux émis par une CA privée peuvent aussi être envoyés. Cela convient aux tests et à un usage limité au réseau interne. Seuls les appareils qui font confiance à ce certificat (ou à cette CA) peuvent se connecter normalement :

- Les navigateurs et téléphones sur lesquels cette CA n’est pas installée affichent un avertissement de sécurité.
- Les autres Zones ne peuvent pas vérifier cette Zone ni résoudre son identité `did:web` : les fonctions entre Zones ne fonctionnent pas.
- L’application BuckyOS ne peut pas se connecter.
- La page de résultat de l’activation ne peut pas vérifier automatiquement si le démarrage a réussi ; vous devez ouvrir vous-même le domaine de la Zone pour le confirmer.

## Implémentation

- `../cyfs-gateway/src/components/cyfs-identity-cert/src/inspect.rs` : vérification des certificats, avec chaque point de contrôle, les types de clé et l’avertissement d’expiration à 30 jours
- `../cyfs-gateway/src/components/cyfs-gateway-lib/src/stack/tls_stack.rs` : la passerelle relit périodiquement le certificat (toutes les 60 secondes)
- `src/kernel/node_daemon/src/domain/` : modes d’hébergement du domaine et sources de certificat ; « Manuel » ne permet que l’envoi d’un certificat ; `MAX_CERTIFICATE_BYTES` dans `service.rs` est la limite pour l’ensemble des fichiers envoyés
- `src/kernel/node_daemon/src/active_server.rs` : vérification et installation du certificat envoyé pendant l’activation
- `src/kernel/node_active/src/components/domain/` : les écrans de domaine et de certificat de la page d’activation ; leurs textes sont dans `src/kernel/node_active/res/zh.json`
- `src/frame/desktop/src/app/settings/components/domain/` : remplacement du certificat et changement de gestion dans « Domaine et certificat » de Desktop ; les textes sont dans `src/frame/desktop/src/i18n/zone-domain.ts`
- `src/kernel/scheduler/src/system_config_agent.rs` : génère la configuration ACME et TLS de la passerelle selon la source du certificat

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Les données essentielles du système](<../../../design/key data.md>)
