<!-- source: doc/zh_CN/flow-kevent-kmsg.md blob: 0a67e030fe18b895c6dc8d469896701dd9b6ae7f -->
# Flux du noyau : kevent et kmsg

En plus des appels kRPC de type question-réponse, les services ont besoin de deux sortes de communication asynchrone : l’une dit « quelque chose a changé, que les intéressés viennent voir », l’autre dit « ce message doit arriver, et il ne compte qu’une fois traité par le destinataire ». BuckyOS confie chacune à un composant du noyau : kevent est le mécanisme de notification d’événements du noyau et livre au mieux ; kmsg est la file de messages fiable du noyau, où les messages sont écrits sur disque, consommés par curseur et acquittés par le consommateur. Cet article présente la répartition des rôles entre les deux, leurs structures de données, les flux d’abonnement et de livraison, la façon dont le code les utilise réellement, et la façon dont événements et messages circulent entre les nœuds. Il s’adresse aux développeurs qui veulent utiliser des événements ou des files dans un service. Après lecture, vous devriez savoir lequel convient à un scénario et comment combiner les deux.

## Pourquoi deux mécanismes

| | kevent | kmsg |
| --- | --- | --- |
| Problème résolu | Prévenir les abonnés qu’« il y a du changement » | Remettre un message de façon fiable à un consommateur |
| Écrit sur disque | Non, en mémoire seulement | Oui, dans une base sled |
| Perte | Possible : coupure du transport, file d’un lecteur pleine, redémarrage du processus | Aucune, sauf au-delà de la durée de conservation ou suppression volontaire |
| Acquittement | Aucun | Le consommateur valide un acquittement (ack), qui fait avancer le curseur |
| Charge utile | JSON, 64 Kio au plus | Octets quelconques, avec métadonnées |
| Où il s’exécute | Dans node-daemon, sur chaque nœud | Un service du noyau à part, `kmsg` |

Dans le code, les deux se combinent toujours de la même façon : **kevent sert à réveiller ; la fiabilité est assurée par kmsg, par une base de données ou par la vérification périodique du consommateur lui-même.** Si kevent perd un événement, le pire est que le consommateur découvre le changement une période d’interrogation plus tard, pas que des données soient perdues. Donc toute donnée dont la perte « provoquerait une erreur » ne doit pas se trouver uniquement dans un événement kevent.

## kevent : notification d’événements au mieux

### Événements et noms

Un événement (`Event`) contient :

- `eventid` : le nom de l’événement ;
- `data` : une charge utile JSON ;
- `source_node` : l’éditeur ;
- `source_pid` : le processus éditeur ;
- `ingress_node` : le nœud qui l’a reçu en premier ;
- `timestamp` : un horodatage en millisecondes.

Les noms d’événements sont de deux sortes :

- Les événements globaux commencent par `/` et se découpent en segments comme un chemin, par exemple `/obj/taskmgr/<task_id>/changed`. Ils sont distribués par le service kevent du nœud local à tous les abonnés correspondants, entre processus et entre conteneurs.
- Les événements locaux ne commencent pas par `/`, par exemple `session_changed`. Ils ne sont distribués qu’à l’intérieur du processus qui les publie et n’en sortent pas.

Un abonnement donne un ensemble de motifs (patterns). Dans un motif global, `*` correspond à un segment et `**` à zéro ou plusieurs segments ; par exemple, `/obj/taskmgr/**` s’abonne à tous les événements de tâches. Les motifs locaux ne peuvent correspondre qu’à un nom exact.

### Circulation au sein d’un nœud

Le service kevent s’exécute dans le processus node-daemon et offre trois points d’entrée :

- Le port HTTP `3181`, chemin `/kapi/kevent` : pour les navigateurs et les appelants sans état. NodeGateway transfère `/kapi/kevent/*` directement ici.
- Le port TCP natif `3183` : pour les processus dans des conteneurs. Une même connexion peut enregistrer plusieurs lecteurs ; quand elle se coupe, ces lecteurs sont tous supprimés.
- Un tampon circulaire en mémoire partagée : pour les processus qui partagent le `/tmp` de l’hôte avec node-daemon. Le fichier par défaut est `/tmp/buckyos_kevent_ringbuffer_v2.shm`.

```mermaid
flowchart LR
    subgraph host[Même nœud]
      K[Services du noyau<br/>mémoire partagée] -- écrit dans son anneau --> R[(Tampon circulaire)]
      R -- thread d’import --> D[Service kevent dans node-daemon]
      A[Application dans un conteneur] -- TCP 3183 --> D
      B[WebUI dans le navigateur] -- HTTP /kapi/kevent --> GW[NodeGateway] --> D
      D -- distribution --> A
      D -- recopie --> R
    end
```

Le runtime buckyos-api choisit le transport selon le type de runtime : les processus de type `Kernel` et `KernelService` (services système lancés directement par node-daemon, dont le panneau de configuration, nfs-server, etc.) utilisent la mémoire partagée ; `AppService` (applications dans des conteneurs) et `FrameService` utilisent le pont TCP, à l’adresse donnée par la variable d’environnement `BUCKYOS_KEVENT_DAEMON_ADDR`, ou à défaut l’adresse des services locaux (dans un conteneur, l’adresse de la passerelle de l’hôte) suivie de `3183`.

Dans la zone de mémoire partagée, chaque processus éditeur occupe un anneau. La zone contient au plus 16 anneaux, chacun de 512 emplacements de 2 Kio ; un événement de plus de 2 Kio une fois sérialisé ne peut pas passer par là, et sa publication échoue avec une erreur. Les anneaux occupés par des processus terminés sont récupérés ; quand plus de 16 processus d’un même nœud utilisent la mémoire partagée en même temps, les derniers arrivés n’obtiennent pas de client kevent et ne peuvent compter que sur leur propre interrogation périodique. node-daemon a un thread d’import qui lit sans cesse tous les anneaux et confie les événements au service kevent pour distribution ; il recopie aussi dans le tampon circulaire les événements arrivés par TCP et HTTP, pour que les processus qui lisent directement la mémoire partagée les voient également.

### S’abonner et lire

En Rust, l’abonné appelle `create_event_reader(patterns)` pour obtenir un lecteur, puis appelle `pull_event(timeout)` en boucle ; l’éditeur appelle `pub_event(eventid, data)`. Chaque lecteur dispose côté serveur d’une file de 1024 éléments ; quand elle est pleine, les événements les plus anciens sont abandonnés.

Le navigateur s’abonne via buckyos-websdk : il envoie un POST à `/kapi/kevent/stream` avec les motifs et un intervalle de maintien en vie, et le serveur renvoie un flux `application/x-ndjson`, un objet JSON par ligne. Sortie réelle sur une Zone de développement :

```text
{"type":"ack","connection_id":"http_stream_5","keepalive_ms":1000}
{"type":"keepalive","at_ms":1796378169166}
```

Quand il y a un événement, une ligne `{"type":"event","event":{...}}` apparaît. Côté navigateur, on ne peut s’abonner qu’à des motifs globaux. `/kapi/kevent/publish` sert à publier des événements globaux par HTTP.

### Ce qui n’est pas garanti

- Si le transport est coupé au moment de la publication (par exemple pendant un redémarrage de node-daemon), l’événement est abandonné ; il est seulement compté et journalisé avec limitation de débit, sans faire échouer l’opération métier de l’appelant.
- Quand un lecteur est lent et que sa file est pleine, les événements les plus anciens sont évincés.
- Rien n’est écrit sur disque ; après un redémarrage du processus ou de node-daemon, les événements antérieurs ont disparu.
- Il n’y a ni acquittement ni renvoi.

## kmsg : la file de messages fiable

### Structures de données

- File : identifiée par un URN (Uniform Resource Name) de la forme `<appid>::<owner>::<name>`, créée par `create_queue`.
- Message : un `Message` a quatre champs. `index` est un numéro de séquence qui croît de façon monotone au sein de la file, `created_at` l’heure d’écriture, `payload` la charge utile en octets, et `headers` des paires clé-valeur de chaînes.
- Abonnement : il a un identifiant d’abonnement et un curseur ; le curseur pointe vers le prochain message à lire.

La configuration de file `QueueConfig` comporte les champs suivants :

- `max_messages` : le nombre maximal de messages conservés ;
- `retention_seconds` : la durée de conservation des messages ;
- `sync_write` : si l’écriture sur disque est synchrone ;
- `keep_acked` : si les messages acquittés sont conservés ;
- quatre champs `other_*_can_*` : si les autres applications et les autres utilisateurs peuvent lire et écrire.

kmsg est un service du noyau, de chemin kRPC `/kapi/kmsg` et de port `4030`. L’ordonnanceur lui attribue une instance, placée sur l’OOD (Owner Online Device, le nœud qui héberge les services centraux) ou sur un nœud de type Server. Les données sont stockées avec sled dans `$BUCKYOS_ROOT/local/kmsg/` sur ce nœud, réparties en plusieurs arbres : files, métadonnées des files, messages, abonnements, etc. Les curseurs des abonnements y sont aussi stockés et survivent au redémarrage du service.

### Envoyer, s’abonner, récupérer, acquitter

```mermaid
sequenceDiagram
    participant P as Producteur
    participant Q as kmsg
    participant C as Consommateur
    P->>Q: post_message(queue, msg)
    Q-->>P: index
    C->>Q: subscribe(queue, position)
    Q-->>C: sub_id
    C->>Q: fetch_messages(sub_id, n, auto_commit=false)
    Q-->>C: [Message...]
    C->>C: Traitement
    C->>Q: commit_ack(sub_id, index)
```

- `subscribe` a trois points de départ : `Earliest` part du message le plus ancien, `Latest` ne lit que les nouveaux messages à venir, `At(index)` part d’un numéro de séquence donné.
- `fetch_messages` prend plusieurs messages à la fois. Quand `auto_commit` est vrai, le curseur avance dès la récupération ; quand il est faux, le consommateur doit appeler `commit_ack`.
- `commit_ack` est un acquittement cumulatif : acquitter jusqu’à un numéro de séquence signifie que ce message et tous les précédents ont été traités.
- `seek` déplace le curseur à une position donnée, pour relire. `read_message` lit directement par numéro de séquence, sans abonnement.

Règles de conservation :

- Par défaut, `keep_acked` est faux : c’est la sémantique producteur-consommateur, un message est supprimé une fois acquitté par tous les abonnements. Quand la consommation fonctionne normalement, la file est presque vide. Une file sans abonnement n’est pas élaguée par cette règle.
- Quand `keep_acked` est vrai, c’est une sémantique de journal : les messages acquittés sont conservés aussi et l’on peut revenir en arrière.
- `max_messages`, `retention_seconds` et `delete_message_before` suppriment des messages, qu’ils aient été consommés ou non. Les files servant à la livraison fiable ne fixent en général pas ces limites.

## Les deux ensemble : kevent réveille, kmsg ou l’interrogation périodique assurent le filet de sécurité

### Exemple 1 : transmettre une entrée à une session d’Agent

OpenDAN (le runtime d’Agents de BuckyOS) crée une file kmsg pour chaque session d’Agent, avec un nom de la forme `opendan.session.<hash>`. Quand une nouvelle entrée arrive :

1. L’expéditeur écrit d’abord l’entrée dans la file avec `post_message` et obtient un numéro de séquence.
2. Il publie ensuite l’événement global `/opendan/<agent_id>/session/<sid>/input`.
3. La boucle de consommation de la session est abonnée à cet événement et attend avec un délai : si l’événement arrive, elle va aussitôt chercher dans kmsg ; si l’événement est perdu, elle va chercher quand même une fois le délai écoulé.
4. Les entrées traitées ne sont acquittées que jusqu’à la position où le traitement est continu.

Quand aucun client kevent n’est disponible (par exemple si l’adresse du pont est inaccessible), OpenDAN revient à la seule interrogation périodique ; cela fonctionne toujours, seulement plus lentement.

### Exemple 2 : attendre la fin d’une tâche

`wait_for_task_end_kevent` de buckyos-api attend la fin d’une tâche dans task-manager :

1. Il s’abonne à `/obj/taskmgr/<task_id>/changed`.
2. À chaque réveil, ou à chaque intervalle d’interrogation, il relit l’état de la tâche par kRPC et s’en tient à l’état lu.
3. Si l’abonnement échoue, il s’appuie uniquement sur l’interrogation périodique.

Ici, la partie fiable est la base de données de task-manager ; l’événement permet seulement à l’attente d’aller lire un peu plus tôt.

### Autres utilisateurs dans le code

| Composant | Événements publiés |
| --- | --- |
| task-manager | Modification d’une tâche `/obj/taskmgr/<task_id>/changed` ; arbre de tâches `/obj/taskmgr/<root_id>/tree` |
| msg-center | Modifications des boîtes aux lettres, de la forme `/obj/msg-center/owners/<owner>/sessions/<sid>/<event>` |
| nfs-server | Modifications des buckets `/bucket/<bucket_id>` ; alertes de quota `/bucket-quota/<kind>/<pool>` |
| aiworkspace, les fournisseurs d’objets d’OpenDAN | Modifications de leurs propres objets, toutes sous la forme `/obj/<host>/...` |

Parmi les abonnés figurent HomeStation, OpenDAN, le Desktop, etc. Les noms d’événements d’objets sont construits de façon unique par `obj_event_key` ; pour s’abonner à un objet et à ses sous-objets, on utilise le motif `.../**` obtenu avec `obj_event_pattern`.

Dans le système, le principal utilisateur de kmsg est l’entrée des sessions d’OpenDAN.

## Contrôle d’accès

Contrairement aux autres services système, aucun des deux n’authentifie actuellement l’appelant :

- kevent : le point d’entrée HTTP `/kapi/kevent/*` n’exige pas de jeton de session, et la passerelle le transfère à kevent avant toute vérification ; les ports `3181` et `3183` écoutent sur toutes les adresses.
- kmsg : il ne vérifie pas les jetons et ne contrôle pas les autorisations de l’appelant ; les quatre champs `other_*_can_*` de `QueueConfig` ne sont actuellement pas appliqués. Tout appelant qui connaît l’URN d’une file peut la lire et y écrire.

La passerelle transfère `/kapi/kevent/*` et `/kapi/kmsg` sans distinguer la provenance de la requête ; on peut donc aussi y accéder par le point d’entrée externe de la Zone (`https://<zone>/kapi/...`). Il faut concevoir en fonction de cet état de fait : ne pas mettre de données sensibles dans les événements ni dans les messages de file, et ne pas considérer un événement ou un message reçu comme la preuve qu’« un service a réellement fait quelque chose » ; quand il faut une information fiable, revenir la lire par une interface de service authentifiée. Les recommandations de pare-feu de l’hôte se trouvent dans [Chemins et ports](../../sdk/fr/enterprise/paths-and-ports.md), et les limites d’autorisations de chaque service dans [Autorisations et confidentialité](permission-and-privacy.md).

## Entre nœuds

Pour l’instant, kevent ne se propage qu’au sein du nœud local : un événement global publié sur un nœud n’est reçu que par les abonnés de ce même nœud. L’abonnement d’un navigateur aboutit sur le nœud vers lequel la passerelle le transfère.

> **Prévu (partiellement implémenté) :** le service kevent dispose déjà d’une interface de transfert vers d’autres nœuds. Le champ `ingress_node` d’`Event` enregistre le nœud qui a reçu l’événement en premier, et seuls les événements reçus sur le nœud local sont retransférés, afin d’éviter les boucles entre nœuds. Ce transfert n’est actuellement branché que dans les tests ; le code de production n’enregistre aucun pair, si bien que dans une Zone à plusieurs nœuds, les changements survenus sur un autre nœud doivent être découverts par interrogation périodique.

kmsg n’a pas ce problème : il n’a qu’une seule instance, et les processus des autres nœuds y accèdent par kRPC via NodeGateway ; le déroulement est décrit dans [Flux du noyau : kRPC de bout en bout](flow-krpc.md). En contrepartie, les données des files ne se trouvent que dans le `local/` de ce nœud ; quand l’instance passe sur un autre nœud, les files existantes ne suivent pas. C’est pourquoi OpenDAN traite « la file n’existe pas » comme un cas récupérable : il réinitialise d’abord la progression de consommation, puis recrée la file sous son nom fixe ; pendant ce temps, les producteurs qui envoient reçoivent une erreur `queue_missing`.

## Implémentation

- `src/kernel/buckyos-api/src/kevent_client.rs` : `KEventClient`, structure des événements, règles des noms et des motifs, choix du transport, publication au mieux
- `src/kernel/buckyos-api/src/kevent_ringbuffer.rs` : le tampon circulaire en mémoire partagée
- `src/kernel/buckyos-api/src/kevent_bridge.rs` : le transport par pont TCP
- `src/kernel/buckyos-api/src/runtime.rs` : construction du client kevent selon le type de runtime, `wait_for_task_end_kevent`
- `src/kernel/buckyos-api/src/object_url.rs` : `obj_event_key`, `obj_event_pattern`
- `src/kernel/buckyos-api/src/task_mgr.rs` : noms des événements de tâches
- `src/kernel/buckyos-api/src/msg_center_client.rs` : noms des événements de boîtes aux lettres
- `src/kernel/buckyos-api/src/bucket_client.rs` : `bucket_event_id`
- `src/kernel/kevent/src/service.rs` : lecteurs, distribution, interface de transfert vers les pairs et règle anti-boucle
- `src/kernel/kevent/src/http.rs` : `/kapi/kevent`, `/stream`, `/publish`
- `src/kernel/kevent/src/native.rs`, `native_server.rs` : protocole natif et serveur TCP
- `src/kernel/node_daemon/src/kevent_server.rs` : démarrage de kevent dans node-daemon, thread d’import du tampon circulaire
- `src/rootfs/etc/boot_gateway.yaml` : règle de transfert de `/kapi/kevent/*`
- `src/kernel/buckyos-api/src/msg_queue.rs` : structures de données, client et répartition RPC de kmsg
- `src/kernel/kmsg/src/main.rs`, `sled_msg_queue.rs` : le service kmsg et le stockage sled
- `src/kernel/scheduler/src/system_config_builder.rs` : `add_kmsg`, spécification du service kmsg
- `src/frame/lib_opendan/src/channel/mod.rs`, `channel/kmsg.rs` : le réveilleur d’OpenDAN et le canal d’entrée kmsg
- `src/frame/lib_opendan/src/ids.rs` : noms des files de session et des événements de réveil
- `src/frame/lib_opendan/src/state/registry.rs` : transmission des entrées et publication de l’événement de réveil
- `src/frame/opendan/src/main.rs` : assemblage du canal kmsg et du réveilleur kevent
- `src/kernel/task_manager/src/server.rs`, `src/frame/msg_center/src/msg_center.rs`, `src/frame/aiworkspace/server/src/main.rs`, `src/frame/nfs_server/src/bucket/mod.rs` : éditeurs d’événements
- buckyos-websdk `src/kevent_client.ts` : abonnement par flux côté navigateur

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Exigences techniques de l’EventBus de BuckyOS](../../design/arch/kevent/kevent.md)
- [Conception du ringbuffer de kevent](../../design/arch/kevent/kevent_ringbuffer.md)
- [Définition de l’interface de kmsg](../../design/arch/kmsg.md)
