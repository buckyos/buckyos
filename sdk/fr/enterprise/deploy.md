<!-- source: sdk/zh_CN/enterprise/deploy.md blob: 9567182cbe0ce8b9e654a200ea05834be99faf16 -->
# Guide de déploiement en entreprise

Cet article s’adresse aux intégrateurs système et aux administrateurs qui déploient BuckyOS sur des serveurs Linux : ce que le serveur doit offrir, comment compiler BuckyOS à partir des sources, l’installer, l’activer, le mettre à niveau et le désinstaller, et par où commencer en cas de problème. Après l’avoir lu, vous pourrez faire d’un serveur une Zone à laquelle on peut se connecter et qu’on peut utiliser. Pour les différences entre les éditions, voir [BuckyOS Enterprise](README.md).

## Vue d’ensemble

Un serveur où BuckyOS est installé n’a qu’un seul service système, `buckyos.service`, qui exécute `node_daemon`. node-daemon est le processus de convergence présent sur chaque nœud : il lit la configuration que ce nœud doit avoir et amène chaque service système et chaque application à l’état cible. Les programmes et les données se trouvent tous sous le répertoire d’exécution `/opt/buckyos/`. Pour le rôle de chaque sous-répertoire, voir [Chemins et ports](paths-and-ports.md).

Le déploiement se fait en trois étapes :

1. Installer. Les fichiers des programmes sont placés dans `/opt/buckyos/`, puis `buckyos.service` est enregistré et démarré.
2. Activer. Tant que le nœud n’a pas de propriétaire, node-daemon sert la page d’activation sur le port 3182. L’activation lie à ce nœud un propriétaire, une identité et un domaine ; le nœud devient alors l’OOD (le nœud qui héberge les services centraux) d’une nouvelle Zone. Après l’activation, le port 3182 est fermé.
3. Se connecter et utiliser. Le premier démarrage prend environ 2 minutes. Ouvrez ensuite le domaine de la Zone dans un navigateur et connectez-vous avec le nom d’utilisateur du propriétaire et le mot de passe défini à l’activation.

Aujourd’hui, un serveur activé devient une Zone à un seul OOD.

## Configuration requise du serveur

- Système d’exploitation : Linux avec systemd.
- Architecture du processeur : x86_64 (`amd64`) ou ARM64 (`aarch64`).
- Droits : l’installation et l’exécution demandent root ; `node_daemon` s’exécute en tant que root.
- Conteneurs : les applications et les Agents tournent dans des conteneurs Docker. Docker doit être installé sur le serveur, avec `docker.service` activé.
- Disque : en plus des données, prévoyez de la place pour les fichiers des programmes, les outils d’extension (`tools/` : ffmpeg, pandoc, python3 et d’autres, partagés par tous les Agents du nœud) et les images de conteneur.
- Heure : l’horloge système doit être juste. Les vérifications de certificat utilisent l’heure du nœud pour décider si un certificat est dans sa période de validité.

### Réseau et mode d’accès

La première étape de la page d’activation est « Choisir l’accès à l’appareil ». Elle détermine comment l’extérieur atteint ce serveur :

| Mode d’accès | Adapté à | Ports à ouvrir depuis Internet |
| --- | --- | --- |
| Relais SN | Serveurs d’un réseau interne sans adresse publique | Aucun ; le trafic est chiffré puis relayé par le SN |
| Connexion directe | Redirection de ports possible, ou adresse IPv6 publique | Rediriger 443 et 2980 ; ou seulement 2980, auquel cas le trafic des navigateurs passe encore par le relais SN |
| IP publique fixe | Serveurs cloud, VPS | 80, 443, 2980 |

Le SN (Super Node) est un nœud d’assistance sur Internet qui fournit aux Zones le DDNS, les défis de certificat et le relais. 2980 est le port par défaut de rtcp. rtcp est le protocole de tunnel de BuckyOS authentifié par les DID des appareils ; les appareils et les clients de la Zone s’en servent pour se connecter directement.

Le serveur doit aussi pouvoir accéder à Internet : pour télécharger les images de conteneur et les outils d’extension, se connecter au SN et demander des certificats à Let’s Encrypt. Si le DNS est réglé sur « API DNS », il doit aussi joindre l’API du fournisseur DNS et le port 53 du DNS faisant autorité. N’ouvrez à Internet aucun port autre que 80, 443 et 2980. Pour le tableau complet des ports, voir [Chemins et ports](paths-and-ports.md).

## Installation

Le dépôt public installe BuckyOS en le compilant à partir des sources : on compile sur une machine de compilation, puis on installe sur le serveur par SSH. Les intégrateurs peuvent ainsi examiner d’abord les sources, puis compiler avec une chaîne d’outils en laquelle ils ont confiance.

### 1. Compiler

Utilisez comme machine de compilation une machine Linux de même architecture que le serveur, car le résultat de la compilation contient le Deno de la machine de compilation. Clonez les trois dépôts `buckyos`, `cyfs-gateway` et `buckyos-websdk` dans le même répertoire parent, puis exécutez `python3 devenv.py --skip-buckyos-dir` à la racine du dépôt `buckyos` pour préparer la chaîne d’outils (`--skip-buckyos-dir` signifie que le répertoire d’exécution n’est pas créé sur la machine de compilation). Pour la liste des dépendances et les options de compilation, voir « Construire BuckyOS à partir des sources » dans [Mettre en place l’environnement de développement](../dev-environment.md). Ensuite :

```bash
cd cyfs-gateway/src && uv run buckyos-build --app=cyfs-gateway amd64
cd ../../buckyos/src && uv run buckyos-build.py amd64
```

Pour ARM64, remplacez `amd64` par `aarch64`. Le résultat de la compilation se trouve sous `src/rootfs/` dans les deux dépôts.

### 2. Copier sur le serveur

`deploy` est un compte SSH du serveur disposant de sudo sans mot de passe. Installez d’abord `buckyos`, puis `cyfs-gateway` :

```bash
cd buckyos/src
uv run buckyos-install --app=buckyos --remote <serveur> --ssh-user deploy --sudo --target-rootfs /opt/buckyos
cd ../../cyfs-gateway/src
uv run buckyos-install --app=cyfs-gateway --remote <serveur> --ssh-user deploy --sudo --target-rootfs /opt/buckyos
```

Quand le répertoire cible n’existe pas ou est vide, `buckyos-install` fait une installation neuve : il copie les fichiers des programmes et initialise les répertoires de données. Quand le répertoire contient déjà une installation, il ne remplace que les fichiers des programmes. Il n’enregistre pas le service système, ne démarre ni n’active rien, ne vérifie pas la compatibilité des applications et ne migre pas les données. N’ajoutez pas `--all` ni `reinstall` : ils nettoient et réinitialisent, ce qui supprime l’identité, la configuration et les données d’exécution.

### 3. Configuration réseau

Générez la configuration réseau sous `buckyos/src` sur la machine de compilation :

```bash
deno run -A make_config.ts release --rootfs /tmp/buckyos-init
```

Copiez les fichiers générés `etc/machine.json`, `etc/product.json` et `bin/node-active/active_config.json` aux mêmes emplacements sous `/opt/buckyos/` sur le serveur. `release` désigne le réseau `buckyos.ai`, `nightly` le réseau `buckyos.io`. Une sauvegarde ne peut être restaurée que sur un nœud du même réseau : les serveurs d’une même organisation doivent donc utiliser la même configuration.

### 4. Images de conteneur

node-daemon ne télécharge pas les images de lui-même. Sur le serveur, téléchargez les images de l’environnement d’exécution des applications et des Agents et des outils d’extension. Pour ARM64, remplacez `amd64` par `aarch64` :

```bash
sudo docker pull paios/aios:latest-amd64
sudo docker pull paios/exttool:latest-amd64
```

Sans ces deux images, les services système tournent normalement, mais les Agents et les applications de script ne peuvent pas être déployés.

### 5. Service système

Sur le serveur, créez `/etc/systemd/system/buckyos.service` :

```ini
[Unit]
Description=buckyos node daemon
After=network.target

[Service]
ExecStart=/opt/buckyos/bin/node-daemon/node_daemon --enable_active
User=root
WorkingDirectory=/opt/buckyos/bin
Restart=always

[Install]
WantedBy=multi-user.target
```

Ne remplacez pas `Restart=always` par `on-failure` : une fois l’activation terminée, node-daemon se termine normalement et compte sur systemd pour le relancer en mode de fonctionnement. Ensuite :

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now buckyos.service
```

### Construire un paquet système

Pour distribuer BuckyOS sous forme de paquet système, exécutez `make_local_pkg.py build-pkg` à la racine du dépôt sur la machine de compilation pour produire un `.deb` (ajoutez `--format rpm` pour un `.rpm`). Le nom du fichier a la forme `buckyos-linux-amd64-<version>.deb`. Le script d’installation du paquet crée le `buckyos.service` ci-dessus et le démarre ; lors d’une mise à niveau, il vérifie d’abord la compatibilité des applications, puis migre les données. Le paquet ne contient pas la configuration réseau : après l’installation, mettez-la en place comme à l’étape 3, puis redémarrez le service. À la désinstallation, le `.deb` n’a pas de script de désinstallation : `apt remove` ne supprime que les fichiers du paquet, et `buckyos.service` reste activé ; le `.rpm` désactive le service à la désinstallation, mais le fichier d’unité reste en place. Dans les deux cas, nettoyez à la main comme indiqué dans « Désinstallation ».

### Utiliser l’installateur officiel

Les versions Linux officielles de BuckyOS sont fournies avec un script d’installation, `linux.sh`. Si vous l’avez, exécutez-le en tant que root pour effectuer toutes les étapes ci-dessus : il installe les dépendances et Docker avec `apt` ou `yum`, télécharge et vérifie le paquet, copie les fichiers, écrit le même `buckyos.service` et le démarre, puis, en cas de succès, vous invite à ouvrir `http://127.0.0.1:3182/index.html`. Options courantes :

| Option | Effet |
| --- | --- |
| `--tag latest\|stable\|nightly` | Choisir le canal de version ; `latest` par défaut |
| `--version <version>` | Installer une version précise |
| `--cluster release\|nightly` | Réseau auquel le nœud se rattache ; `release` par défaut pour une nouvelle installation. Un nœud qui a déjà une identité ne peut pas changer de réseau |
| `--silent` | Sans interaction : si, avant la mise à niveau, une application se révèle incapable de se charger sur la nouvelle version, la mise à niveau est annulée |
| `--auto-update` | Mettre à niveau seulement si BuckyOS est déjà installé et qu’une version plus récente existe ; sinon ne rien faire |

## Activation

### Ouvrir la page d’activation

La page d’activation écoute sur `0.0.0.0:3182` et ne demande pas de connexion : la première personne qui l’ouvre peut activer le nœud à son nom. N’ouvrez donc pas le port 3182 à Internet.

- Serveur sur un réseau local : sur un ordinateur du même réseau, ouvrez `http://<adresse du serveur>:3182/`.
- Serveur cloud : créez un tunnel SSH sur votre ordinateur, laissez ce terminal ouvert, puis ouvrez `http://127.0.0.1:3182/` :

  ```bash
  ssh -N -L 3182:127.0.0.1:3182 <utilisateur>@<serveur>
  ```

### Les quatre étapes de la page d’activation

1. Choisir l’accès à l’appareil : choisissez d’après le tableau ci-dessus. Si vous choisissez « IP publique fixe », saisissez l’adresse IPv4 publique ; l’IPv6 est facultative.
2. Votre compte SN (BNS) : pour créer un compte, saisissez un nom d’utilisateur, une adresse e-mail, un code d’invitation et un mot de passe administrateur (qui sert aussi ensuite à se connecter à la Zone), puis générez une phrase de récupération de 12 mots. La phrase de récupération est le seul moyen de récupérer l’identité du propriétaire : notez les mots dans l’ordre et conservez-les en lieu sûr. BNS est le système de noms décentralisé de BuckyOS, et le nom d’utilisateur est le nom du propriétaire sur BNS. Si vous êtes déjà inscrit, cliquez sur « Je suis déjà inscrit » et saisissez le nom d’utilisateur, le mot de passe et la phrase de récupération.
3. Configurer le domaine : choisissez l’une des deux options.
   - Utiliser le sous-domaine fourni par le SN, de la forme `<nom d’utilisateur>.web3.buckyos.ai`. Vous n’avez à vous occuper ni du DNS ni des certificats.
   - Utiliser votre propre domaine, par exemple `home.example.com`. Choisissez ensuite qui gère le DNS : « Géré par le SN » demande seulement d’ajouter un enregistrement TXT et un enregistrement NS chez votre fournisseur DNS actuel, et ne prend pas en charge un domaine racine ; « API DNS » prend un jeton de votre fournisseur DNS, et le nœud écrit les enregistrements et renouvelle le certificat (pour savoir comment l’obtenir chez chaque fournisseur, voir [Configuration des fournisseurs DNS](dns-providers/README.md)) ; avec « Manuel », vous ajoutez vous-même les enregistrements et envoyez un certificat générique. Pour le certificat, vous pouvez choisir « Émis et renouvelé automatiquement » (Let’s Encrypt) ou « Envoyer mon certificat » ; voir [Certificats personnels](custom-cert.md). La page vérifie toutes les 10 secondes, et vous ne pouvez continuer que lorsque toutes les vérifications sont passées.
4. Vérifier et activer : contrôlez le DID du propriétaire, le DID de la Zone et la route d’accès. « Compte de cette machine pour vos Agents » détermine sous quel compte Linux les Agents disposant de l’accès à l’hôte exécutent des commandes sur cette machine. Par défaut, aucun compte n’est indiqué : les Agents ne peuvent pas exécuter de commandes sur cette machine. Choisir root donne à ces Agents le contrôle total de ce serveur.

Après un clic sur « Activer », le nœud écrit l’identité et la configuration, puis commence son premier démarrage. Si vous activez à travers un tunnel SSH, la page de résultat peut indiquer qu’elle ne peut pas confirmer le succès du démarrage. C’est normal : ouvrez le domaine de la Zone dans un navigateur pour le confirmer.

### Activation hors ligne sans SN

L’activation par la page web demande toujours un compte SN. Pour se passer complètement du SN, activez en ligne de commande sur le serveur. Vous obtenez une Zone d’identité `did:web:<domaine>`, et le mode d’accès est fixé à « IP publique fixe » :

```bash
sudo systemctl stop buckyos.service
sudo /opt/buckyos/bin/buckyos provision check --root /opt/buckyos \
  --domain corp.example.com --owner-name admin \
  --owner-key-backup /secure-backup/corp-owner.pem
sudo /opt/buckyos/bin/buckyos provision activate --root /opt/buckyos \
  --domain corp.example.com --owner-name admin \
  --owner-key-backup /secure-backup/corp-owner.pem
sudo systemctl start buckyos.service
```

`check` vérifie seulement les arguments et le répertoire cible, et n’écrit rien. `activate` génère les clés du propriétaire et de l’appareil, et écrit la clé privée du propriétaire dans le nouveau fichier indiqué par `--owner-key-backup` (son répertoire doit déjà exister) ; vous saisissez le mot de passe administrateur dans le terminal. On arrête d’abord le service pour que personne ne puisse activer ce nœud par la page d’activation au même moment. Ensuite, `buckyos provision status --root /opt/buckyos` vérifie que les fichiers écrits par l’activation hors ligne sont complets.

Une Zone activée ainsi n’a ni DNS configuré ni point d’entrée HTTPS :

- Vous ajoutez vous-même les enregistrements A/AAAA du domaine ; `--public-ip` sert seulement à générer les instructions sur les enregistrements.
- ZoneGateway (le point d’entrée externe de la Zone) ne sert que HTTP sur le port 80 et n’écoute pas sur 443.
- Après l’activation, vous ne pouvez pas non plus passer à l’hébergement par le SN ou à l’API DNS, ni envoyer un certificat, dans « Paramètres » : cela ne s’applique qu’aux Zones dont l’hébergement de domaine a été configuré à l’activation.

Si vous avez besoin de HTTPS, il faut le fournir en dehors de BuckyOS, par exemple avec un proxy inverse placé devant le serveur, qui détient un certificat générique pour le domaine, termine le TLS et transmet au port 80.

## Ajouter d’autres nœuds (prévu)

> **Prévu (partiellement implémenté) :** Ajouter des nœuds à une Zone existante pour former un cluster de 3 OOD ou plus n’est pas encore possible. La page d’activation comme `buckyos provision activate` ne créent qu’un seul OOD (`ood1`), et la topologie affichée dans « Gestion du cluster » dans Desktop est en lecture seule. Pour les parties déjà implémentées de la prise en charge de plusieurs OOD, voir [BuckyOS Enterprise](README.md).

## Mise à niveau

Avant de mettre à niveau, faites une sauvegarde comme indiqué dans [Données essentielles, sauvegarde et restauration](backup-and-key-data.md).

Sur un serveur installé à partir des sources, mettez à jour avec le nouveau résultat de compilation :

```bash
sudo systemctl stop buckyos.service
# Sur la machine de compilation, copiez les nouveaux fichiers avec les deux mêmes commandes buckyos-install qu’à l’installation
B=$(sudo /opt/buckyos/bin/node-updater/node_updater --version)
sudo /opt/buckyos/bin/node-updater/node_updater migrate --root /opt/buckyos \
  --target-build "$B" --profile full --security-root /opt/buckyos/security \
  --mode interactive --result /root/migrate-result.json
sudo systemctl start buckyos.service
sudo /opt/buckyos/bin/node-updater/node_updater record-install --root /opt/buckyos --target-build "$B"
```

`buckyos-install` ne fait que copier des fichiers : vous lancez donc vous-même la migration des données. `migrate` convertit les données au format de la nouvelle version. Ne démarrez le service que si `status` vaut `success` dans le fichier de résultat. En cas d’échec, `recovery` dans le résultat indique si les données sont restées intactes ; dans ce cas, remettez d’abord les fichiers des programmes de l’ancienne version, ou restaurez à partir de la sauvegarde. Donnez à `--profile` le type d’édition indiqué dans `etc/product.json` (`full` si ce fichier n’existe pas). `record-install` enregistre que cette installation est terminée, afin que la version affichée dans « Paramètres » et par `buckyos system info` soit mise à jour. Cette méthode ne vérifie pas si les applications installées peuvent se charger sur la nouvelle version : les applications développées avec un SDK plus ancien que ce qu’exige le nouveau système ne pourront plus se charger après la mise à niveau.

Si vous avez installé à partir d’un paquet système, installez le paquet de la nouvelle version. Son script d’installation vérifie la compatibilité et migre les données.

Si vous avez installé avec l’installateur officiel, relancer la même commande d’installation effectue la mise à niveau : il télécharge et vérifie la nouvelle version, vérifie avec `node_updater preflight` la compatibilité des applications installées (si une application ne peut pas se charger, une exécution interactive demande s’il faut continuer, et `--silent` annule ; le serveur n’est pas affecté), arrête le service, exécute `node_updater migrate`, puis remplace les fichiers des programmes et démarre le service. S’il est interrompu, relancer la même commande reprend à partir de l’étape enregistrée. `--auto-update` convient à votre propre tâche planifiée.

## Désinstallation

Les fichiers d’identité se trouvent tous dans le répertoire d’exécution : supprimer seulement les fichiers des programmes ne ramène pas le nœud à l’état non activé. Pour réactiver le nœud comme une autre Zone, utilisez `node_updater reset` (voir [Données essentielles, sauvegarde et restauration](backup-and-key-data.md)) ; il n’est pas nécessaire de désinstaller.

Quand vous êtes sûr que la Zone de ce nœud n’est plus nécessaire, sauvegardez d’abord, puis désactivez le service, supprimez les conteneurs et les volumes des applications, et enfin supprimez le répertoire d’exécution :

```bash
sudo systemctl disable --now buckyos.service
sudo rm -rf /etc/systemd/system/buckyos.service /etc/systemd/system/buckyos.service.d
sudo systemctl daemon-reload
sudo docker rm -f $(sudo docker ps -aq --filter label=buckyos.app_instance_id)
sudo docker volume rm $(sudo docker volume ls -q --filter name=buckyos-instance-) buckyos-tools
sudo rm -rf /opt/buckyos
```

Si vous avez installé à partir d’un paquet système, supprimez le paquet avec `apt remove buckyos` (ou `rpm -e buckyos`) après la troisième ligne. Si vous avez installé avec l’installateur officiel, vous pouvez utiliser à la place son script de désinstallation `uninstall.sh` : par défaut, il arrête et supprime le service, termine les processus, supprime les conteneurs des applications et les fichiers des programmes, et conserve les données, la configuration et l’identité ; `--delete-data` supprime en plus les données, l’identité étant toujours conservée ; `--dry-run` liste seulement ce qui serait supprimé.

## Consulter l’état et diagnostiquer

Vérifiez d’abord que le service tourne :

```bash
systemctl status buckyos.service
```

Sur le serveur, l’outil en ligne de commande `buckyos` s’exécute avec l’identité d’appareil de ce nœud et a besoin de root pour lire la clé privée de l’appareil. En exécution non interactive, ajoutez `--yes` pour confirmer l’utilisation de l’identité de l’appareil :

```bash
sudo /opt/buckyos/bin/buckyos --yes system info      # version, numéro de build, canal de publication
sudo /opt/buckyos/bin/buckyos --yes system status    # ressources de l’hôte et services configurés
sudo /opt/buckyos/bin/buckyos --yes log services     # services qui ont des journaux
sudo /opt/buckyos/bin/buckyos --yes log query --service node_daemon --level error --limit 100
sudo /opt/buckyos/bin/buckyos --yes log export --services scheduler,node_daemon --path /root/logs.zip
sudo /opt/buckyos/bin/buckyos --yes diagnostic collect --services scheduler,node_daemon
```

Le `state` de `system status` provient du processeur, de la mémoire et du disque de l’hôte. La liste des services ne contient que les services configurés, et l’état de chacun est `unknown` : elle ne permet pas de savoir si un service donné fonctionne bien ; pour cela, consultez les journaux. `diagnostic collect` crée une tâche qui collecte un paquet de diagnostic et attend sa fin. Exportez le `bundle_id` du résultat avec `diagnostic export <bundle_id> --path <fichier>` ; les paquets de diagnostic sont conservés 1 heure. La sortie de `log` et de `diagnostic` est déjà expurgée et peut être envoyée au support.

Les journaux bruts se trouvent dans `/opt/buckyos/logs/<service>/`, par exemple `logs/node_daemon/node_daemon.<pid>.log`. Pour changer le niveau de journalisation, créez `logs/log_settings.cfg` (TOML) et définissez `level` dans la section `[default]` ou dans une section portant le nom du service. Le changement prend effet au prochain démarrage du service.

Par où commencer dans les cas courants :

- La page d’activation ne s’ouvre pas : vérifiez que `buckyos.service` tourne, que le nœud n’a pas déjà été activé (le port 3182 se ferme après l’activation) et que le tunnel SSH est toujours connecté.
- Le domaine ne s’ouvre pas après l’activation : la page de résultat de l’activation indique si le nœud n’a pas fini de démarrer, si le domaine ne se résout pas encore, ou si le certificat ou le transfert n’est pas prêt. Si vous êtes sur le même réseau local que le serveur, votre routeur ne permet peut-être pas d’atteindre sa propre adresse publique depuis l’intérieur ; essayez avec les données mobiles.
- Domaine et certificat : connectez-vous en tant que propriétaire au bureau de la Zone (Desktop, le bureau BuckyOS ouvert dans un navigateur) et consultez les vérifications et l’état du certificat dans « Paramètres » > « Configuration de la Zone » > « Domaine et certificat ». Si le certificat n’arrive toujours pas à être émis, le système cesse de le demander ; après avoir corrigé la cause, cliquez sur « Redemander ».
- Ports : sur le serveur, vérifiez avec `ss -ltn` que 80, 443 et 2980 sont à l’écoute, puis confirmez depuis l’extérieur que le pare-feu les laisse passer.
- Le déploiement d’un Agent ou d’une application de script échoue : vérifiez que le serveur dispose des deux images `paios/aios` et `paios/exttool`.

## Implémentation

- `src/kernel/node_daemon/` : node-daemon ; `src/active_server.rs` est le service d’activation (port 3182), et `src/paios_images.rs` recherche les images de conteneur
- `src/kernel/node_active/` : le front-end de la page d’activation ; ses textes sont dans `res/zh.json`
- `src/kernel/node_daemon/src/domain/` : vérification de votre propre domaine, écriture des enregistrements DNS et sources de certificat
- `src/kernel/node_updater/` : vérification de compatibilité et migration des données lors des mises à niveau (`preflight`, `migrate`), enregistrement des installations (`record-install`), sauvegarde et restauration
- `src/kernel/buckyos-api/src/completed_install.rs`, `src/kernel/sys_config_service/src/install_info.rs` : enregistrement des installations et version affichée
- `src/bucky_project.yaml` : les modules installés et les chemins des données ; `buckyos-install` et la création de paquets le lisent tous deux
- `src/buckyos-build.py` : le point d’entrée de la compilation de BuckyOS
- `../buckyos-devkit/src/install.py`, `../buckyos-devkit/pyproject.toml` : l’implémentation de `buckyos-install`, et les points d’entrée de commandes comme `buckyos-build`
- `src/make_config.ts` : génère les configurations réseau `release` et `nightly`
- `../buckyos-base/src/buckyos-kit/src/machine_config.rs` : lecture de `etc/machine.json` et valeurs par défaut
- `make_local_pkg.py`, `src/publish/` : création des paquets `.deb` et `.rpm` ; les scripts d’installation sont dans `src/publish/deb_pkg/`
- `../buckyos-websdk/cli/modules/provision.ts`, `../buckyos-websdk/src/provision_activate.ts` : activation hors ligne `buckyos provision`
- `../buckyos-websdk/cli/modules/system.ts`, `log.ts`, `diagnostic.ts` : les commandes `buckyos system`, `log` et `diagnostic`
- `src/kernel/scheduler/src/system_config_agent.rs` : les conditions de génération du port 443 de ZoneGateway (`zone_tls`)
- `src/frame/desktop/src/app/settings/components/domain/` : « Domaine et certificat » dans Desktop
- `../buckyos-base/src/buckyos-kit/src/log_util.rs` : le répertoire des journaux et `logs/log_settings.cfg`

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Guide de déploiement de BuckyOS en entreprise (version de conception)](../../../design/sdk/buckyos-deploy.md)
