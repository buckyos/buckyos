<!-- source: sdk/zh_CN/enterprise/backup-and-key-data.md blob: 9e7eb246d2a1067e43e33099653644756b8f205d -->
# Données essentielles, sauvegarde et restauration

Cet article s’adresse aux administrateurs responsables de la sécurité des données des serveurs BuckyOS : quelles données d’une Zone sont essentielles, et ce qui se passe si chacune est perdue ; comment sauvegarder avec `node_updater` ; comment restaurer sur la même machine, ou sur une autre machine ou un autre système hôte. Pour une description complète de chaque répertoire, voir [Chemins et ports](paths-and-ports.md).

## Données essentielles

Les données d’une Zone se répartissent en trois couches : l’identité du propriétaire est entre les mains du propriétaire lui-même ; l’identité du nœud et la configuration de la Zone sont sur le nœud ; au-dessus viennent les données des utilisateurs et des services.

### Hors du serveur : la clé privée du propriétaire

La clé privée du propriétaire (la personne à qui appartient la Zone, qui est aussi le premier utilisateur créé à l’activation) n’est pas conservée sur le serveur :

- Avec l’activation par la page web, la clé privée est générée à partir des 12 mots de la phrase de récupération que le propriétaire a notés ; la phrase de récupération en est la sauvegarde.
- Avec l’activation hors ligne en ligne de commande, c’est le fichier écrit par `buckyos provision activate --owner-key-backup`.

Les sauvegardes du serveur ne la contiennent pas. Si la phrase de récupération ou le fichier de clé privée est perdu, l’identité du propriétaire ne peut pas être récupérée, et les opérations qui demandent la signature du propriétaire deviennent impossibles, par exemple réémettre le document d’appareil lors d’une restauration vers un autre type d’édition. Conservez-les à part et hors ligne.

### Les données essentielles du nœud

| Données | Emplacement (relatif au répertoire d’exécution) | Remarques |
| --- | --- | --- |
| Identité du nœud | `etc/node_identity.json` | Le nœud n’est considéré comme activé que si ce fichier existe. Sans lui, le nœud revient à l’attente d’activation |
| Document DID et clé privée de l’appareil | `local/identity/<appareil>.<hôte de la Zone>/`, `security/<appareil>.<hôte de la Zone>/` | Si la clé privée de l’appareil est perdue, le SN et les autres Zones ne reconnaissent plus cet appareil |
| Configuration de démarrage | `security/start_config.json` | Contient le document du propriétaire, le nom de la Zone, l’empreinte du mot de passe administrateur et le mode d’hébergement du domaine ; le nœud s’en sert pour initialiser system-config au premier démarrage |
| Document de Zone | `etc/zone_document.jwt`, etc. | Les informations de démarrage de la Zone, signées par le propriétaire |
| Base de données de system-config | `local/system_config/` | Toute la configuration de la Zone : utilisateurs, appareils, configuration des services et des applications, autorisations, clé privée de signature de verify-hub. La perdre, c’est perdre la Zone |
| Bases de données des services et des applications | `data/<service>/`, `data/<utilisateur>/<application>/`, `data/.fsdb/` | Messages, tâches, espaces de travail, autorisations des fichiers, enregistrements de partage, etc. |
| Fichiers des utilisateurs et répertoires de travail des Agents | `data/home/<utilisateur>/` | Les fichiers de l’utilisateur, les données des applications, le répertoire de travail de chaque Agent |
| Données partagées de la Zone | `data/srv/library/`, `data/srv/publish/` | La bibliothèque partagée au sein de la Zone et le contenu publié vers l’extérieur |
| Stockage d’objets | `storage/` | Les objets et les blocs de fichiers de NamedStore ; les données proprement dites de nombreux services s’y trouvent |
| Jeton du fournisseur DNS | `security/dns_credentials/` | Vous pouvez en créer un nouveau dans la console du fournisseur |
| Certificat du domaine de la Zone | `local/identity/<domaine>/`, `local/identity/_.<domaine>/` ; la clé privée dans les répertoires de même nom de `security/` | Si un certificat émis automatiquement est perdu, le système en émet un nouveau. Un certificat envoyé (`renewal.manager` vaut `manual` dans `server.meta.json`) ne peut pas être récupéré par le système : téléchargez-le de nouveau auprès de la CA ou faites-le réémettre |

Ne sont pas essentielles et peuvent être reconstruites en cas de perte : les fichiers des programmes (`bin/`, sauf `applist.json`), `libexec/`, les outils d’extension `tools/`, les journaux `logs/`, les caches `data/cache/`, les fichiers temporaires, ainsi que le volume nommé Docker de chaque instance d’application et les images de conteneur.

## L’outil de sauvegarde : node_updater

La sauvegarde et la restauration d’une machine entière sont assurées par `node_updater`, situé dans `/opt/buckyos/bin/node-updater/node_updater`. Exécutez-le en tant que root, car il lit et écrit tout le répertoire d’exécution. Les utilisateurs de BuckyOS Desktop font la même chose dans « Sauvegarde et restauration » de l’application BuckyOS, qui l’appelle elle aussi.

| Sous-commande | Effet |
| --- | --- |
| `status` | L’état du nœud : activé ou non, propriétaire, en fonctionnement ou non, opération inachevée ou non |
| `export` | Exporte les données du nœud dans un nouveau répertoire de sauvegarde |
| `inspect` | Vérifie qu’une sauvegarde est complète, et que ce nœud peut la restaurer |
| `import` | Restaure une sauvegarde sur un nœud vide |
| `reset` | Ramène le nœud à l’état fraîchement installé et non activé |
| `verify` | Après une restauration, visite une à une les adresses externes enregistrées dans la sauvegarde pour confirmer qu’elles fonctionnent toujours |

Chaque sous-commande écrit son résultat en JSON dans le chemin indiqué par `--result`. Le `status` du résultat indique le succès ou la raison du refus, par exemple `not_stopped` (le service tourne encore), `not_empty` (le nœud cible n’est pas vide) ou `no_space` (pas assez d’espace sur la cible).

```bash
sudo /opt/buckyos/bin/node-updater/node_updater status --root /opt/buckyos --result /root/status.json
```

### Quelques choix de conception

- Le service est arrêté pendant l’export. Les bases de données et le stockage d’objets sont écrits en permanence pendant le fonctionnement ; seule une copie à l’arrêt garantit la cohérence. La Zone est inaccessible pendant l’export. Une fois la copie terminée, l’outil vérifie que le service n’a pas été démarré et que les données n’ont pas été modifiées entre-temps ; sinon, il supprime ce que cette exécution a écrit et renvoie `source_changed`.
- La sauvegarde n’est pas chiffrée : c’est un dossier ordinaire. Elle contient la clé privée de l’appareil, le jeton DNS, la clé privée du certificat et toutes les données ; conservez-la avec autant de soin qu’un disque dur. Vous pouvez la traiter ensuite avec vos propres outils, par exemple la compresser, la chiffrer ou la synchroniser sur un NAS.
- La sauvegarde ne dépend pas du système hôte. Les fichiers sont rangés selon leur chemin relatif au répertoire d’exécution et peuvent être restaurés entre Linux, Windows et macOS. Pour cela, les noms de fichiers sont vérifiés avant l’export : si un nom ne peut pas être stocké sur l’un des systèmes hôtes (par exemple s’il contient `:`), l’export est refusé (`unportable_names`) et le résultat liste ces noms. Renommez-les puis exportez à nouveau, ou ajoutez `--no-validate` pour sauter la vérification, au prix d’une sauvegarde impossible à restaurer sur certains systèmes.
- Seules les Zones à un seul OOD sont prises en charge. Quand le document de Zone a plus d’un OOD, l’export renvoie `unsupported_topology`.

## Sauvegarde

```bash
sudo /opt/buckyos/bin/node-updater/node_updater export \
  --root /opt/buckyos --dest /backup --stop \
  --result /root/export-result.json
```

- `--dest` doit être un répertoire existant, et ne doit pas se trouver dans le répertoire d’exécution.
- `--stop` signifie que si le service tourne, il est d’abord arrêté puis redémarré après l’export ; sans cette option, l’export est refusé tant que le service tourne. Ajoutez `--leave-stopped` pour laisser le service arrêté après l’export, ce qu’on veut lors d’une migration vers une autre machine.
- `--dry-run` ne fait qu’analyser : il estime la taille et vérifie l’espace cible et les noms de fichiers, sans arrêter le service ni copier.

L’export produit `/backup/BuckyOS-Backup-<hôte de la Zone>-<heure UTC>/`, qui contient :

- `backup.json` : le manifeste. Seule une sauvegarde dont le `state` vaut `complete` est complète.
- `index/files.jsonl` : le chemin et l’empreinte de chaque fichier.
- `payload/` : les données, rangées selon leur chemin relatif au répertoire d’exécution.
- `verify/checklist.json` : les adresses publiées vers l’extérieur, utilisées pour les vérifications de réception après une restauration.

La sauvegarde comprend `data/`, `storage/`, `local/`, `etc/`, `security/` et `bin/applist.json`, mais pas les fichiers des programmes qu’ils contiennent, ni les fichiers propres à cette machine (comme `etc/machine.json` et `etc/product.json`), ni les caches. Les emplacements de stockage hors du répertoire d’exécution vers lesquels pointe `storage/named_store.json` sont aussi exportés ; dans la sauvegarde, ils sont placés sous `storage/<ID du stockage>/`, et après restauration ils se trouvent dans le `storage/` de la nouvelle machine. Les paquets des applications, les images de conteneur et les caches de dépendances ne sont pas dans la sauvegarde ; après une restauration, le système les prépare de nouveau, ce qui demande un accès à Internet pour les téléchargements.

La cible doit disposer de 5 % d’espace de plus que les données, et d’au moins 64 Mo de plus. Si la cible est en FAT32 et qu’il y a des fichiers de 4 Go ou plus, l’export est refusé. Le répertoire et les fichiers de la sauvegarde appartiennent à l’utilisateur qui a lancé `sudo`, avec les permissions 0700 et 0600.

> **Prévu :** Les sauvegardes planifiées, les sauvegardes incrémentales et les sauvegardes vers une Zone ou vers le cloud ne sont pas encore implémentées. Aujourd’hui, chaque export est une copie complète et demande l’arrêt du service. La sauvegarde et la restauration des Zones à plusieurs OOD font partie des capacités de cluster de BuckyOS Enterprise, elles aussi prévues.

## Restauration

Une restauration ne peut écrire que sur un nœud vide : fraîchement installé, non activé et sans données. Un nœud activé ou contenant des données est refusé (`not_empty`) ; videz-le d’abord avec `reset`.

### Restaurer sur une autre machine

1. Installez BuckyOS sur le nouveau serveur, sans l’activer. La configuration réseau `etc/machine.json` doit être la même qu’avant (voir le [Guide de déploiement en entreprise](deploy.md)) ; si la sauvegarde vient de `buckyos.ai` et que le nouveau nœud se rattache à `buckyos.io` (ou l’inverse), `environment_mismatch` est renvoyé.
2. Copiez le répertoire de sauvegarde sur le nouveau serveur.
3. Inspectez la sauvegarde. Avec `--deep`, l’empreinte de chaque fichier est contrôlée :

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater inspect \
     --backup /backup/BuckyOS-Backup-<...> --root /opt/buckyos --deep \
     --result /root/inspect-result.json
   ```

4. Importez :

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater import \
     --root /opt/buckyos --backup /backup/BuckyOS-Backup-<...> \
     --skip-owner-check --stop --start-after --mode interactive \
     --result /root/import-result.json
   ```

5. Après le démarrage, faites la vérification de réception :

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater verify \
     --backup /backup/BuckyOS-Backup-<...> --via local \
     --result /root/verify-result.json
   ```

L’import écrit d’abord les données et l’identité en dernier ; s’il échoue en cours de route, le nœud redevient vide et vous pouvez simplement recommencer. `--stop` arrête d’abord le service fraîchement installé, et `--start-after` le démarre après l’import. `--mode` est obligatoire : `interactive` pose des questions si nécessaire, `silent` n’en pose pas.

À propos de la confirmation du propriétaire : l’import demande une preuve de restauration signée par le propriétaire (`--owner-proof`), qui prouve que le propriétaire a consenti à cette restauration. L’application BuckyOS la génère automatiquement lors d’une restauration, avec une validité de 10 minutes. Quand vous restaurez en ligne de commande sur le serveur, l’opérateur a déjà les droits root et peut la sauter avec `--skip-owner-check`.

Quand le type d’édition diffère (par exemple, restaurer une sauvegarde de l’édition Lite de Desktop sur l’édition complète sous Linux), `inspect` fournit un document d’appareil que le propriétaire doit signer de nouveau ; passez-le à `import` avec `--device-doc`. Si vous utilisez `--skip-owner-check` sans le fournir, l’import se termine normalement, mais avertit que certaines applications pourraient ne pas pouvoir être planifiées.

`verify --via local` visite depuis cette machine les adresses enregistrées dans la sauvegarde : partages de fichiers, contenu Public, objets `/ndn/`, adresses externes de HomeStation et d’AiWorkspace. Une fois le chemin d’accès externe (SN ou DNS) basculé vers la nouvelle machine, refaites la vérification depuis Internet avec `--via public`. Si la Zone utilise un certificat émis par une CA privée, ajoutez `--ca <certificat racine PEM>`. `--wait-secs` fixe le nombre maximal de secondes d’attente avant que les services soient prêts ; 300 par défaut.

Si l’adresse publique de la nouvelle machine diffère de l’ancienne, vérifiez que les enregistrements A/AAAA du domaine pointent déjà vers la nouvelle adresse. Après la restauration sur la nouvelle machine, ne redémarrez pas le même nœud sur l’ancienne : une même identité de nœud ne peut pas tourner sur deux machines à la fois.

### Différences en changeant de système hôte

Lors d’une restauration entre Linux, Windows et macOS, l’outil convertit l’écriture des chemins. Certains éléments ne sont pas entièrement conservés :

- Le compte Linux qu’utilisent les Agents sur l’hôte (`etc/host_account.json`) n’est restauré que si la nouvelle machine est aussi sous Linux et possède ce compte ; sinon, il faut le définir de nouveau.
- Le contenu des espaces de travail des Agents qui dépend du système hôte doit être reconstruit.
- Les volumes des instances d’application et les caches des Agents ne sont pas dans la sauvegarde ; par exemple, l’état de connexion du navigateur d’Agent est perdu.

### Revenir à une sauvegarde sur la même machine

Réinitialisez d’abord, puis importez :

```bash
sudo /opt/buckyos/bin/node-updater/node_updater reset \
  --root /opt/buckyos --stop --mode interactive \
  --result /root/reset-result.json
```

`reset` supprime la zone de données (`data/`, `storage/`, `local/`, et le contenu de `etc/` et de `security/` qui appartient à la Zone), conserve les fichiers des programmes et les fichiers propres à cette machine, et le nœud revient à l’état non activé. Avant de supprimer, il sauvegarde les fichiers d’identité (identité du nœud, document de Zone, clés privées de l’appareil et des certificats, jeton DNS, etc.) dans le répertoire indiqué par `--identity-backup`. Sans cette option, ils vont dans `buckyos_backup/` du répertoire personnel de l’utilisateur qui a lancé `sudo`, dans un répertoire nommé sur le modèle `BuckyOS-Identity-<hôte de la Zone>-<heure UTC>`. Avec `--mode silent`, ajoutez `--yes` pour confirmer. Ajoutez `--start-after` pour démarrer le service après la réinitialisation ; le nœud attend alors l’activation.

Après la réinitialisation, restaurez avec l’`import` ci-dessus. `reset` est aussi le moyen de réactiver un nœud comme une autre Zone : les fichiers d’identité se trouvent tous dans le répertoire d’exécution, et supprimer seulement les fichiers des programmes ne ramène pas le nœud à l’état non activé.

## Implémentation

- `src/kernel/node_updater/src/main.rs` : le point d’entrée en ligne de commande et les arguments de chaque sous-commande
- `src/kernel/node_updater/src/backup/scope.rs` : les chemins inclus dans les sauvegardes et ceux qui en sont exclus, le périmètre de suppression de `reset` et celui de la sauvegarde d’identité
- `src/kernel/node_updater/src/backup/export.rs` : l’export, la vérification d’OOD unique, la vérification d’espace, NamedStore hors du répertoire d’exécution, le nommage du répertoire de sauvegarde
- `src/kernel/node_updater/src/backup/inspect.rs` : l’inspection des sauvegardes, la concordance du réseau
- `src/kernel/node_updater/src/backup/import.rs` : l’import, la vérification de nœud vide, la preuve de restauration du propriétaire
- `src/kernel/node_updater/src/backup/convert.rs` : la conversion lors d’une restauration entre systèmes hôtes
- `src/kernel/node_updater/src/backup/reset.rs` : la réinitialisation, et la sauvegarde d’identité qui la précède
- `src/kernel/node_updater/src/backup/verify.rs` : la vérification de réception des adresses après une restauration
- `src/kernel/node_updater/src/backup/live.rs` : déterminer si le service tourne, l’arrêter et le démarrer
- `src/kernel/node_updater/src/backup/device_doc.rs` : le document d’appareil re-signé quand le type d’édition change
- `buckyos-node-control` (`crates/node-control` dans [buckyos-client-libs](https://github.com/buckyos/buckyos-client-libs)) : arrêt et démarrage de `buckyos.service` via systemd sous Linux
- `src/kernel/buckyos-api/src/backup_checklist.rs` : les types partagés de la liste de réception ; la liste de chaque service se trouve dans `src/frame/nfs_server/src/backup_checklist.rs`, `src/frame/homestation/src/backup_checklist.rs` et `src/frame/aiworkspace/store/src/backup_checklist.rs`
- `src/kernel/buckyos-api/src/portable_name.rs` : les règles de noms de fichiers entre systèmes hôtes

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Les données essentielles du système](<../../../design/key data.md>)
- [Les chemins dans BuckyOS](../../../design/path_usage.md)
