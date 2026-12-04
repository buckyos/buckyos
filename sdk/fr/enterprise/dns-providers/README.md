<!-- source: sdk/zh_CN/enterprise/dns-providers/README.md blob: a8c6fcefb1b523fbd779c5c6621869c3e0e3ab9f -->
# API DNS : obtenir un jeton chez chaque fournisseur

Si vous activez le nœud avec votre propre domaine et choisissez « API DNS » pour le DNS, vous devez créer un jeton chez votre fournisseur DNS. Le nœud s’en sert pour écrire les enregistrements DNS, puis émettre et renouveler les certificats. Pour les étapes de la page d’activation, voir le [Guide de déploiement en entreprise](../deploy.md#les-quatre-étapes-de-la-page-dactivation).

Chaque fournisseur a sa page. Les champs à remplir sur la page d’activation portent le même nom que dans la console de chaque fournisseur.

| Fournisseur | Page | Le jeton peut-il être limité à un seul domaine | Expire-t-il |
| --- | --- | --- | --- |
| Cloudflare | [cloudflare.md](cloudflare.md) | Oui | Peut rester sans échéance |
| GoDaddy | [godaddy.md](godaddy.md) | Non trouvé | 1 an au maximum |
| AWS Route 53 | [route53.md](route53.md) | Oui, jusqu’au nom d’enregistrement | Non |
| Porkbun | [porkbun.md](porkbun.md) | Oui | Non précisé par la documentation officielle |
| IONOS | [ionos.md](ionos.md) | Non trouvé | Non précisé par la documentation officielle |
| OVHcloud | [ovh.md](ovh.md) | Oui | Durée illimitée possible |
| Hetzner | [hetzner.md](hetzner.md) | Non, tout le projet | Non précisé par la documentation officielle |
| Gandi | [gandi.md](gandi.md) | Oui | 1 an au maximum |
| DigitalOcean | [digitalocean.md](digitalocean.md) | Non | Choisi à la création |
| Google Cloud DNS | [google_cloud.md](google_cloud.md) | En partie | Non par défaut |
| Azure DNS | [azure.md](azure.md) | Oui | 24 mois au maximum |
| Name.com | [namecom.md](namecom.md) | Non trouvé | Non précisé par la documentation officielle |
| Hostinger | [hostinger.md](hostinger.md) | Non, équivaut à votre utilisateur | Choisi à la création |
| deSEC | [desec.md](desec.md) | Oui, à régler par l’API | Peut rester sans échéance |
| INWX | [inwx.md](inwx.md) | Non vérifié | Utilise le mot de passe du compte |
| netcup | [netcup.md](netcup.md) | Non trouvé | Non précisé par la documentation officielle |
| TransIP | [transip.md](transip.md) | Non trouvé | Non précisé par la documentation officielle |
| Alibaba Cloud | [alidns.md](alidns.md) | Oui | Non |
| Tencent Cloud DNSPod | [dnspod.md](dnspod.md) | Oui | Non |
| SAKURA Cloud (さくらのクラウド) | [sakura.md](sakura.md) | Non vérifié | Non précisé par la documentation officielle |

## Règles communes

- **Les enregistrements que le nœud écrit.** Pour le domaine `home.example.com`, seulement ces quatre noms : `home.example.com`, `*.home.example.com`, `_pkx.home.example.com` et `_acme-challenge.home.example.com`. Les types sont A, AAAA, CNAME et TXT. Aucun autre enregistrement n’est touché. Quand un enregistrement existant doit être modifié, il est d’abord listé et attend votre confirmation.
- **Ne limitez pas l’IP source.** L’adresse publique d’une connexion internet domestique change. Avec une telle limite, le jeton cesse soudain de fonctionner.
- **Ne fixez pas une courte durée de validité.** Le nœud utilise ce jeton longtemps pour renouveler les certificats. Si le jeton doit expirer, choisissez la durée la plus longue et remplacez-le avant l’échéance.
- **N’utilisez pas la clé principale du compte.** Quand le domaine et les autorisations peuvent être limités, limitez-les comme l’indique la page. Pour un fournisseur marqué « tout le compte » ou « tout le projet », quiconque a le jeton peut aussi modifier d’autres choses à l’intérieur.
- **Où le jeton est conservé.** Uniquement sur le nœud lui-même, dans `$BUCKYOS_ROOT/security/dns_credentials/`, avec les permissions 0600. Il n’est écrit ni dans la configuration du système, ni dans les journaux, ni dans les fichiers d’activation. L’outil de sauvegarde le sauvegarde.
- **Le nœud doit pouvoir joindre le port 53 sur Internet.** Les vérifications interrogent directement les NS faisant autorité pour votre domaine. Autorisez le port 53 en UDP et en TCP.
- **La mention « expérimental ».** Pour un fournisseur marqué « expérimental » sur la page d’activation, le code est écrit, mais personne ne l’a encore essayé avec un vrai compte.

## Domaine racine

Quand le domaine est le domaine entier que vous gérez chez le fournisseur (par exemple `example.com`) :

- Mode d’accès « IP publique fixe » (`wan`) : des enregistrements A / AAAA sont écrits. Cela fonctionne.
- Autres modes d’accès : un domaine racine ne peut généralement pas porter de CNAME. Utilisez plutôt un sous-domaine, par exemple `home.example.com`. Le DNS chez Cloudflare fait exception.

## Remplacer ou révoquer un jeton

1. Créez un nouveau jeton dans la console du fournisseur.
2. Dans Desktop, ouvrez « Paramètres » > « Configuration de la Zone », cliquez sur « Remplacer le jeton » dans « Domaine et certificat », puis saisissez le nouveau jeton. Le propriétaire de la Zone doit être connecté et confirmer avec son mot de passe.
3. Une fois la vérification réussie, supprimez l’ancien jeton dans la console du fournisseur.

Quand le jeton cesse de fonctionner ou que le renouvellement échoue, le système prévient le propriétaire. Si le certificat n’arrive toujours pas à être émis, le système cesse de le demander. Après avoir corrigé la cause, cliquez sur « Redemander » dans « Paramètres » > « Configuration de la Zone » > « Domaine et certificat ».

## Fournisseurs non pris en charge

| Fournisseur | Raison | Que faire |
| --- | --- | --- |
| Namecheap | Il faut d’abord un nombre minimum de domaines ou un montant de dépenses, et enregistrer une liste blanche IPv4 ; son API supprime les enregistrements qui ne sont pas soumis ensemble | Utiliser « Géré par le SN » |
| Squarespace (anciennement Google Domains) | Pas d’API DNS publique | Utiliser « Géré par le SN » |
| お名前.com, ムームードメイン, Xserver ドメイン | Pas d’API DNS accessible aux utilisateurs ordinaires | Utiliser « Géré par le SN » |

Si vous avez votre propre certificat, vous pouvez aussi utiliser « Manuel » ; voir [Certificats personnels](../custom-cert.md).

## Implémentation

- `src/kernel/node_active/res/dns_providers/` : noms affichés des champs de chaque fournisseur sur la page d’activation
- `src/kernel/node_daemon/src/domain/` : planification, écriture et vérification des enregistrements DNS ; le jeton est conservé dans `security/dns_credentials/`
- `../cyfs-gateway/src/components/cyfs-dns-provider/` : client de l’API DNS de chaque fournisseur et liste des fournisseurs (`table.rs`)
- `src/frame/desktop/src/app/settings/components/domain/` : « Domaine et certificat » dans Desktop, avec le remplacement du jeton et la nouvelle demande
