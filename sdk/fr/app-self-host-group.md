<!-- source: sdk/zh_CN/app-self-host-group.md blob: 8143d048caea292f13ab0f17d371063de1b945cb -->
# Extensions de groupe auto-hébergé

Un groupe auto-hébergé est un groupe hébergé par la Zone de son propriétaire. Les applications BuckyOS peuvent ajouter des capacités métier à ces groupes : créer à partir d’une configuration un « groupe d’assistance » ou un « groupe de cours », intégrer dans le groupe des pages de l’application, laisser l’application prendre des décisions métier quand quelqu’un rejoint le groupe, y écrit ou lit des messages, envoyer et recevoir les messages du groupe par l’interface propre à l’application, et laisser l’application émettre des identifiants de connexion pour ses propres clients externes afin de les faire entrer dans une conversation du groupe. Cet article s’adresse aux développeurs tiers qui veulent bâtir sous forme de groupes des activités comme le service client, les communautés ou les cours. Il explique d’abord ce qu’est un groupe auto-hébergé et ce que peuvent faire les extensions, puis suit le processus de développement : comment écrire chaque sorte d’extension, ses autorisations et la façon de la déboguer.

Les extensions ont en général besoin d’un backend ; avant de lire, il est utile de savoir écrire une [application de script](app-script-host.md), et de savoir comment une application obtient son identité et appelle les services système ([BuckyOS Runtime](runtime.md)).

## Qu’est-ce qu’un groupe auto-hébergé

Un groupe auto-hébergé est un groupe standard, doté de son propre DID de groupe, hébergé par le service de messages msg-center sur la Zone du propriétaire du groupe (un ensemble d’appareils appartenant à l’utilisateur). Le DID du groupe se place sous le nom de la Zone du propriétaire et utilise la même méthode que le DID de la Zone : par exemple, si la Zone est `did:web:test.buckyos.io`, le DID du groupe est `did:web:<identifiant du groupe>.test.buckyos.io`.

Quelques faits de base déterminent la conception des extensions :

- La Zone du propriétaire du groupe est la seule autorité. La liste des membres, les conversations, l’ordre des messages et les décisions d’autorisation sont tous traités dans le msg-center de la Zone du propriétaire. Les membres d’autres Zones peuvent aussi rejoindre le groupe et y envoyer et recevoir des messages, mais les règles ne s’appliquent que du côté du propriétaire.
- En matière de confiance, « c’est le propriétaire du groupe qui décide ». Les messages ne sont pas chiffrés de bout en bout, et le propriétaire du groupe peut lire toutes les conversations du groupe. Les extensions n’y changent rien : ce sont des logiques métier que le propriétaire ajoute à son propre groupe.
- MessageHub (l’application de messagerie du Desktop : discussions privées, discussions de groupe et notifications) est le client par défaut. Les panneaux, annonces, etc. déclarés par une extension sont affichés par MessageHub.
- Les données du groupe (configuration, membres, messages) sont conservées par msg-center. Les données métier propres à l’application (tickets, correspondances de comptes, données utilisées par les hooks) sont conservées et sauvegardées par l’application elle-même.

Les conversations d’un groupe se répartissent en plusieurs sessions de groupe (Session, `session_id` dans les interfaces). Pour les distinguer des sessions d’Agent et des sessions de connexion, cet article dit toujours « session de groupe » :

- Session de groupe par défaut : la discussion principale du groupe, dont font partie tous les membres ; son `session_id` est vide.
- Session de groupe nommée : une conversation ouverte à part dans le groupe, par exemple un ticket ou une leçon. Elle a son propre périmètre de membres et ses propres règles, et peut être créée à partir d’un modèle.
- Invité (guest) : une personne qui ne participe qu’à une session de groupe nommée sans être membre du groupe, par exemple un client externe.

Les membres ont trois rôles : `owner`, `admin` et `member`. Chaque rôle a un ensemble de capacités, par exemple `group.update_config` (modifier la configuration), `session.create` (créer des sessions de groupe) ou `session.post` (écrire). `owner` a toutes les capacités ; `admin` a par défaut toutes les capacités sauf `group.update_role` et `group.read_all` (lire toutes les sessions de groupe) ; `member` n’a par défaut que `session.post` et `session.read`.

## Ce que peuvent faire les extensions

| Moyen d’extension | Ce qu’il fait | Où s’exécute le code |
| --- | --- | --- |
| Configuration du groupe | Écrit en une fois, à la création du groupe, les modèles, les règles, l’annonce, les limites, les panneaux et les hooks, puis les modifie par révision | L’application appelle msg-center |
| Panneaux | Intègre une page de l’application dans les détails d’une session de groupe de MessageHub | Le sous-domaine propre à l’application, ouvert dans une iframe |
| Hooks métier | Quand quelqu’un rejoint le groupe, y écrit ou lit des messages, la Zone du propriétaire du groupe rappelle le service HTTP de l’application, qui décide d’autoriser ou de refuser | Le service HTTP de l’application |
| Client personnalisé | Les pages propres à l’application lisent et écrivent directement les messages du groupe, et l’accès au groupe peut leur être réservé | Les pages de l’application |
| Connexion des clients par l’application | L’application émet des identifiants de connexion pour ses propres clients externes, qui peuvent ainsi entrer dans une session de groupe donnée | Le backend de l’application appelle control-panel |

Ces moyens peuvent se combiner. Un groupe d’assistance typique : la configuration crée le groupe et un modèle de ticket, un panneau affiche un résumé des tickets, des hooks mettent en place une liste d’autorisation à l’entrée et le filtrage des messages, et la connexion des clients par l’application donne à chaque client un lien personnel.

Les extensions ne peuvent pas contourner les règles de la Zone du propriétaire du groupe : chaque déclaration est validée par msg-center à l’écriture, et les hooks ne peuvent par défaut que restreindre les autorisations (pour l’exception, voir « Hooks métier »).

## Préparation

L’application doit être installée dans la Zone du propriétaire du groupe. Les panneaux doivent être servis par un sous-domaine d’application de cette Zone, et la connexion des clients par l’application utilise l’identité de service propre à l’application. L’approche habituelle consiste à écrire une application de script avec backend, dont les pages et le backend sont tous deux sous son sous-domaine.

Toutes les interfaces de groupe sont des méthodes kRPC de msg-center, à l’adresse `/kapi/msg-center`. Le SDK TypeScript n’a pas de fonctions dédiées aux interfaces de groupe ; appelez-les avec le client kRPC générique, par exemple `buckyos.getServiceRpcClient('msg-center').call('group.create', {...})`. Il y a deux sortes d’appelants :

- Les pages de l’application, sous leur propre sous-domaine, appellent avec la session de connexion de l’utilisateur courant. L’acteur dans le groupe est cet utilisateur.
- Le backend de l’application appelle avec sa propre identité de service (par la NodeGateway du nœud ; voir [BuckyOS Runtime](runtime.md)). L’acteur dans le groupe est le propriétaire de l’instance d’application, et le client est cette application.

Dans les deux cas, le groupe sait de quelle application vient la requête : l’identifiant d’application contenu dans le jeton de session est justement ce que vérifie `allowed_clients` dans « Client personnalisé ».

L’acteur est déterminé par le jeton de session et ne peut pas être indiqué dans les paramètres (passer `actor_did` est refusé, avec le motif `actor-is-derived-from-authentication`). Les utilisateurs ordinaires, les administrateurs et les applications ont tous le droit de créer des groupes ; celui qui appelle `group.create` devient le propriétaire du groupe.

Les opérations d’écriture peuvent porter une `idempotency_key` : un même acteur qui réessaie avec la même clé obtient le résultat de la première tentative ; la même clé avec une requête différente est refusée (`idempotency-key-reused`). `group.create` et `group.apply_config` l’exigent (sans elle : `idempotency-key-required`).

## Configuration du groupe

### Créer un groupe

`group.create` crée en un seul appel le groupe, sa configuration et ses sessions de groupe nommées initiales :

```json
{
  "idempotency_key": "support-2026-001",
  "group_id": "support",
  "profile": { "name": "Groupe d’assistance" },
  "configuration": { "...": "voir plus bas" },
  "sessions": [{ "session_id": "tickets", "template": "support", "title": "Tickets" }]
}
```

- `group_id` est facultatif ; c’est l’identifiant contenu dans le DID du groupe : de 1 à 63 lettres minuscules, chiffres ou `-`, sans `-` au début ni à la fin. À défaut, il est généré aléatoirement. Vous pouvez aussi indiquer un DID indépendant avec `group_did` ; dans ce cas, le document de ce DID doit avoir l’appelant comme `controller`, cette Zone comme `host`, et `group` comme `entity_type`.
- Chaque élément de `sessions` peut porter `session_id`, `template`, `membership`, `rule_overrides` et `title` (64 caractères au plus). Il existe aussi `invitations`, pour inviter des membres en même temps.
- L’appel renvoie `group_did`, la révision de la configuration `revision`, et les secrets de hook nouvellement générés `hook_secrets` (voir « Hooks métier »).

Une configuration complète à recopier se trouve dans `supportGroupConfig` de `test/test_msg_center/group_ext_sample/common.ts`.

### Structure de la configuration

| Clé | Signification |
| --- | --- |
| `schema_version` | Toujours `1` |
| `required_features` | Les fonctions dont dépend cette configuration. Valeurs possibles : `sessions`, `session_guests`, `message_relations`, `read_markers`, `hooks`, `allowed_clients`, `panels`. Une valeur que l’hébergeur ne reconnaît pas fait échouer l’écriture (`unsupported-required-feature:<valeur>`), pour éviter qu’une configuration ne soit appliquée en partie sur un système qui ne la prend pas en charge |
| `profile` | Profil du groupe, par exemple `name` |
| `membership` | Mode d’adhésion `join_policy` (`invite_only`, `request_and_approve`, `open` ; par défaut `invite_only`) ; visibilité de la liste des membres `member_list_visibility` (`members`, `admins_only`, `public` ; par défaut `members`) ; entrée publique des invités `guest_entry` |
| `roles` | L’ensemble des capacités de chaque rôle |
| `default_session` | Les règles de la session de groupe par défaut |
| `session_templates` | Les modèles de sessions de groupe nommées : `{ "<nom du modèle>": { "membership": ..., "rules": ... } }` |
| `limits` | Les limites |
| `display` | Les informations d’affichage au niveau du groupe |
| `access` | Les clients autorisés à accéder au groupe (voir « Client personnalisé ») |
| `extensions.panels` | Les déclarations de panneaux (voir « Panneaux ») |

Règles d’une session de groupe (`default_session` et les `rules` des modèles) :

| Clé | Signification |
| --- | --- |
| `post`, `react` | Qui peut écrire, qui peut réagir : `"all_participants"` (par défaut), `{"only": [...]}` (un sous-ensemble de `owner`, `admin`, `member`, `guest`), `"nobody"` |
| `history` | `from_join` (par défaut, seulement les messages postérieurs à l’arrivée) ou `all` |
| `history_before_join` | Avec `from_join`, combien des derniers messages antérieurs à son arrivée un nouveau participant peut encore voir ; 32 par défaut |
| `allow_guests` | Si les invités sont autorisés ; non par défaut |
| `edit` | `edit_window_ms`, `recall_window_ms` : pendant combien de temps on peut modifier ou retirer un message |
| `receipts` | Accusés de lecture : `hidden` (par défaut), `count`, `readers` |
| `slow_mode_ms` | Intervalle du mode lent |
| `hooks` | Liaisons de hooks métier |
| `panels` | Les id des panneaux supplémentaires à afficher dans cette session de groupe |
| `display` | Informations d’affichage au niveau de la session, qui remplacent les éléments de même nom au niveau du groupe |

Le `membership` d’un modèle détermine le périmètre des membres d’une session de groupe nommée : `"inherit"` (tous les membres du groupe, par défaut), `{"roles": ["owner", "admin"]}` (les membres ayant ces rôles), `"explicit"` (ajoutés un par un). Seules les sessions de groupe nommées peuvent autoriser les invités, et leur périmètre ne peut pas être `inherit` ; sinon l’écriture est refusée (`guests-require-named-restricted-session`).

Comment les règles s’appliquent :

- `default_session` ne s’applique qu’à la session de groupe par défaut, et aux hooks d’adhésion au niveau du groupe.
- Une session de groupe nommée utilise les règles de son modèle, auxquelles s’ajoutent ses propres remplacements (`rule_overrides` à la création de la session ou dans `group.update_session`). Une session de groupe sans modèle utilise les règles par défaut intégrées plus ses remplacements.

Contenu de `display` : `announcement` (l’annonce, 4096 caractères au plus), `links` (32 au plus, liens `https`, titres de 128 caractères au plus), `files` (32 au plus, `{ "title", "obj_id" }`), `featured_members` (32 DID de membres au plus).

Les valeurs par défaut de `limits` sont aussi des maximums : `max_members` 500, `max_sessions` 10000, `max_guests_per_session` 20, `max_message_bytes` 65536, `receipts_max_members` 100, `max_panels` 8 ; la fréquence d’écriture est d’au plus `messages_per_window` messages par personne toutes les `rate_window_ms` millisecondes, par défaut 20 toutes les 10000 millisecondes (les Agents utilisent `agent_messages_per_window`, 10 par défaut). La configuration ne peut que les resserrer : les quantités ne peuvent que baisser, et `rate_window_ms` ne peut qu’augmenter ; toute violation donne `invalid-group-limits`.

### Modifier la configuration

`group.apply_config` modifie la configuration par un JSON Merge Patch :

```json
{
  "group_did": "did:web:support.test.buckyos.io",
  "expected_revision": "<revision actuelle>",
  "idempotency_key": "set-announcement-1",
  "patch": { "display": { "announcement": "Service suspendu pendant la fête du Printemps" } }
}
```

- Il faut la capacité `group.update_config`, et `expected_revision` doit être la révision actuelle ; sinon la demande est refusée (`revision-conflict:<révision actuelle>`). Ainsi, deux gestionnaires qui modifient la configuration en même temps ne s’écrasent pas l’un l’autre.
- Toute la configuration est revalidée après la fusion, et les règles des sessions de groupe existantes doivent elles aussi repasser la validation ; des limites inférieures à l’utilisation actuelle sont refusées (`limits-below-current-usage`).
- L’appel renvoie la nouvelle `revision` ; si cette écriture a ajouté de nouveaux hooks, il renvoie aussi `hook_secrets`.

Pour lire, utilisez `group.get_config` (toute la configuration) et `group.list_sessions` (les `panels`, `display` et `rules` effectivement en vigueur pour chaque session de groupe). Ni l’un ni l’autre ne renvoie les secrets de hook.

## Panneaux

Un panneau est une page d’application que MessageHub affiche dans les détails d’une session de groupe, par exemple un résumé des tickets ou l’avancement d’un cours.

### Déclaration

Déclarez les panneaux dans `extensions.panels` :

```json
{
  "extensions": {
    "panels": [
      { "id": "tickets", "title": "Tickets", "entry_url": "https://crm.test.buckyos.io/panel/", "scope": "group" },
      { "id": "sla", "title": "SLA", "entry_url": "https://crm.test.buckyos.io/panel/?view=sla", "scope": { "sessions": ["tickets"] } }
    ]
  }
}
```

- `id` : lettres minuscules, chiffres et `-`, de 1 à 63 caractères, unique dans le groupe.
- `title` : de 1 à 64 caractères.
- `entry_url` : doit être en `https`, sans nom d’utilisateur, mot de passe ni fragment `#` ; l’hôte doit être un sous-domaine d’application de la Zone du propriétaire du groupe, c’est-à-dire `<application>.<domaine de la Zone>` ou `<application>-<domaine de la Zone>`. Sinon l’écriture est refusée (`invalid-panel-decl:untrusted-origin:<id>`).
- `scope` : `"group"` (par défaut) affiche le panneau dans toutes les sessions de groupe ; `{ "sessions": [...] }` ne l’affiche que dans les sessions de groupe listées. Les `panels` des règles de session de groupe permettent aussi d’ajouter des panneaux aux sessions de groupe selon leur modèle.

### Ce que reçoit la page

MessageHub ouvre le panneau dans une iframe dont le `sandbox` vaut `allow-scripts allow-same-origin allow-forms`, et ajoute à l’URL des paramètres de requête :

| Paramètre | Signification |
| --- | --- |
| `group_did` | Le DID du groupe |
| `session_id` | L’id de la session de groupe nommée ; absent pour la session de groupe par défaut |
| `session` | L’adresse canonique de la session de groupe |
| `locale` | La langue actuelle de l’interface |

MessageHub ne transmet au panneau ni le jeton, ni le DID, ni les cookies de la personne qui le consulte. La page du panneau appelle `/kapi/msg-center` avec la session de connexion de son propre sous-domaine, par exemple `group.list_messages` pour compter les tickets, et msg-center décide de ce qu’elle peut lire d’après l’identité de cette session.

Quelques limites :

- Le `sandbox` ne contient ni `allow-popups` ni `allow-top-navigation` : le panneau ne peut pas ouvrir de nouvelle fenêtre, ni faire naviguer la page englobante. Si la personne ne s’est encore jamais connectée à cette application, le panneau peut seulement l’inviter à ouvrir d’abord l’application seule pour s’y connecter.
- Quand le point d’entrée de service de l’adresse du panneau n’autorise pas les invités, les requêtes sans le cookie de connexion de cette application sont redirigées par la passerelle vers la page de connexion de la Zone.
- La passerelle n’ajoute ni `X-Frame-Options` ni CSP `frame-ancestors` aux réponses des applications. N’ajoutez pas non plus vous-même à la page du panneau d’en-têtes qui interdisent son intégration, sinon elle ne s’affichera pas dans MessageHub.

Une erreur de panneau n’affecte pas la session de groupe elle-même : MessageHub vérifie d’abord que l’adresse est joignable, et si le chargement n’est pas terminé au bout de 10 secondes, il affiche « Ce panel n’est pas disponible. » et un bouton Réessayer ; si l’adresse n’est pas une origine de confiance, il affiche seulement un avertissement, sans charger la page. Sur téléphone, un panneau ouvert occupe toute la page.

## Hooks métier

Les hooks permettent à l’application de participer aux décisions d’autorisation : à un moment donné, la Zone du propriétaire du groupe signe une requête et l’envoie au service HTTP de l’application, qui répond par une autorisation ou un refus.

### Liaison

Elle s’écrit dans les `hooks` des règles de session de groupe :

```json
{ "point": "post", "service": "https://crm.test.buckyos.io/hook", "may_grant": true, "on_unavailable": "deny", "timeout_ms": 2000 }
```

| Clé | Signification |
| --- | --- |
| `point` | Le moment : `join` (adhésion au groupe, ou entrée d’un invité dans une session de groupe), `post` (écriture), `read` (lecture des messages) |
| `service` | L’adresse de rappel, `http` ou `https`, sans nom d’utilisateur ni mot de passe |
| `on_unavailable` | Que faire si le service est indisponible : `deny` (refuser) ou `native_only` (ignorer ce hook et décider selon les règles propres du groupe) |
| `timeout_ms` | Délai d’expiration, de 1 à 30000 millisecondes |
| `may_grant` | Seulement pour `post` : à `true`, un hook qui autorise peut permettre d’écrire à quelqu’un qui n’en a normalement pas le droit |
| `result_ttl_ms` | N’a d’effet que pour `read` : durée de mise en cache d’une autorisation, pour éviter un rappel à chaque lecture |

Le rappel est envoyé par msg-center : l’adresse doit donc être joignable depuis le nœud de la Zone du propriétaire qui exécute msg-center, et msg-center ne suit pas les redirections. Quand le service de hook est sous le sous-domaine de l’application, son point d’entrée de service doit autoriser les invités (`allow_guest: true`) : sinon la passerelle redirige vers la page de connexion les rappels sans cookie de connexion, et le hook est considéré comme indisponible. L’authenticité des requêtes est garantie par la signature décrite plus bas.

Quand il est appelé :

- `join` : quand un membre rejoint le groupe (invitation acceptée, demande approuvée, adhésion libre), ce sont les hooks de `default_session` qui sont utilisés ; quand un invité entre dans une session de groupe nommée (invitation à la session acceptée, demande soumise par l’entrée publique des invités), ce sont les hooks de cette session de groupe.
- `post` : chaque message envoyé dans une session de groupe.
- `read` : la lecture des messages, des changements et de la liste des sessions de groupe, ainsi que la mise à jour de la position de lecture.

Quand plusieurs hooks sont liés au même moment, ils sont appelés dans l’ordre : si l’un d’eux refuse, l’opération est refusée (`hook-denied`) ; si l’un d’eux est indisponible et que son `on_unavailable` vaut `deny`, l’opération est refusée (`hook-unavailable`). Un hook ne peut autoriser que ce que les règles propres du groupe autorisent ; la seule exception est le `may_grant` de `post`. Pour une session de groupe liée à un hook d’écriture avec `may_grant`, `group.check_access { group_did, session_id, action: "session.post" }` renvoie `"allowed": "hook_dependent"` ; la possibilité réelle d’écrire dépend du résultat de l’envoi.

Quelques comportements à connaître :

- Quand une écriture est refusée par un hook, `msg.post_send` répond normalement avec `ok: false` et `reason: "hook-denied"` ; quand le hook est indisponible, l’appel lui-même échoue avec `hook-unavailable`, et l’appelant peut réessayer.
- `group.list_sessions` et `group.changes` filtrent le contenu des sessions de groupe dont le hook de lecture refuse ou est indisponible : l’appel réussit, mais la liste est incomplète ; lire directement cette session de groupe renvoie une erreur.
- Les hooks sont appelés de façon synchrone dans la transaction de base de données de l’opération d’écriture, et pendant l’attente les autres écritures font la queue (sur le stockage SQLite par défaut, ce sont toutes les écritures de msg-center). Un hook ne doit servir qu’à une vérification rapide d’éligibilité, avec un délai court ; n’y faites pas de tâches longues.

### Requête et signature

La requête est un `POST`, `Content-Type: application/json`, dont le corps est :

```json
{ "operation": "post", "actor": "<DID de l’acteur>", "group_did": "...", "group_host": "<DID de la Zone du propriétaire du groupe>", "session_id": "tickets", "msg": { "...": "l’objet message pour une écriture, null aux autres moments" } }
```

Pour la session de groupe par défaut et l’adhésion au niveau du groupe, `session_id` vaut `null`. L’application répond par un HTTP 2xx avec `{"decision": "allow"}` ou `{"decision": "deny"}`. Un statut autre que 2xx, un dépassement de délai, un corps illisible ou l’absence de `decision` comptent tous comme une indisponibilité. La requête ne contient aucun jeton de service de msg-center.

Chaque requête porte deux en-têtes :

- `X-BuckyOS-Hook-Timestamp` : l’heure Unix, en secondes ;
- `X-BuckyOS-Hook-Signature` : un HMAC-SHA256 en hexadécimal minuscule, dont la clé est le secret de cette liaison (en octets UTF-8) et le message `"<timestamp>." + corps brut`.

L’application doit vérifier la signature avant tout traitement : refuser si l’heure diffère de plus de 300 secondes de l’horloge locale, refuser si la signature ne correspond pas. Le code de vérification pour Deno est `verifyHookRequest` dans `test/test_msg_center/group_ext_sample/common.ts` ; il ne dépend d’aucun runtime BuckyOS. En Rust, on peut utiliser `buckyos_api::verify_group_hook_signature`.

### Secrets

Le secret est généré par la Zone du propriétaire du groupe à l’écriture de la liaison (une chaîne base64url de 43 caractères), et n’apparaît qu’une seule fois, dans la réponse à cette écriture : les résultats de `group.create`, `group.apply_config`, `group.create_session` et `group.update_session` contiennent `hook_secrets`, dont chaque élément est `{ "scope", "index", "secret" }`. `scope` vaut `default_session`, `template:<nom du modèle>` ou `session:<id de la session de groupe>`, et `index` est la position de la liaison dans le tableau `hooks`. Ensuite, aucune interface ne permet de le relire : l’application doit le conserver elle-même (ne l’écrivez pas dans les journaux et ne le versionnez pas dans un dépôt de code).

Pour changer un secret, utilisez `group.rotate_hook_secret { group_did, session_id, index }`, qui renvoie la nouvelle `revision` et le nouveau `secret`. Sans `session_id`, il s’agit d’un hook de la session de groupe par défaut ; quand une session de groupe ne redéfinit pas elle-même ses `hooks`, c’est le secret de son modèle qui change, et toutes les sessions de groupe qui utilisent ce modèle changent ensemble. Après le changement, les requêtes signées avec l’ancien secret ne passent plus la vérification, et le service est traité comme « indisponible » : remettez donc rapidement le nouveau secret au service de hook.

## Client personnalisé

Une application peut construire un client de groupe complet avec ses propres pages, sans dépendre de MessageHub. Les interfaces utilisées :

| Interface | Usage |
| --- | --- |
| `group.list_by_member` | Les groupes dont fait partie l’utilisateur courant, et les invitations aux groupes et aux sessions de groupe qu’il a reçues |
| `group.list_sessions` | Les sessions de groupe d’un groupe, avec les panneaux, les informations d’affichage et les règles en vigueur pour chacune |
| `group.list_messages { group_did, session_id, after_seq, limit }` | Liste les messages page par page par numéro de séquence (numéros de séquence et id d’objet) ; avec `with_object: true`, renvoie aussi les objets message |
| `group.changes` | Les changements incrémentaux |
| `group.update_read_marker { group_did, session_id, last_read_seq }` | Met à jour la position de lecture |
| `msg.post_send` | Envoie un message : le `kind` de l’objet message est `group_msg`, la liste `to` contient le DID du groupe, et `to_session` est l’id de la session de groupe |

La page des invités de MessageHub est écrite avec ces interfaces ; son code, dans `src/frame/desktop/src/app/messagehub/guest/` et `src/frame/desktop/src/app/messagehub/datamodel/sessionApi.ts`, peut servir de référence.

Si vous voulez que ce groupe ne soit accessible que par votre application, définissez `access` :

```json
{ "access": { "allowed_clients": { "only": ["<votre AppId>"] }, "allow_unverified_remote": false } }
```

- `allowed_clients` vaut `"any"` par défaut. Une fois réglé sur `{"only": [...]}`, seuls les appels dont le jeton de session porte un identifiant d’application de la liste sont acceptés ; les autres sont refusés (`client-not-allowed`). Pour la session de connexion des pages de l’application comme pour l’identité de service de son backend, l’identifiant d’application est l’AppId de cette application, par exemple `buckyos-systest.buckyos.bns.did` ; MessageHub dans le Desktop utilise `control-panel`.
- Cette restriction s’applique aussi au propriétaire du groupe, y compris pour modifier la configuration et supprimer le groupe. Si `control-panel` n’est pas dans la liste, le propriétaire ne peut plus ouvrir, modifier ni supprimer ce groupe dans le Desktop, et ne peut agir que par les applications listées.
- Quand des membres d’autres Zones accèdent au groupe par des appels entre Zones, la Zone du propriétaire ne peut pas vérifier quel client ils utilisent. `allow_unverified_remote` à `true` autorise ces appels ; à `false` (par défaut), il les refuse.

## Clients externes : invités et connexion par l’application

### Entrée des invités dans une session de groupe

Les clients externes participent à une session de groupe nommée en tant qu’invités, sans entrer dans la liste des membres du groupe. Il y a deux façons :

- Invitation par un membre du groupe : `group.invite_session_guest { group_did, session_id, member_did }`, que la personne invitée accepte avec `group.accept_session_invitation`.
- Entrée publique des invités : configurez `membership.guest_entry`, par exemple `{ "session_template": "support", "max_open_per_guest": 3, "auth_methods": { "password": true } }`. Un invité en fait la demande par `group.submit_guest_request` (avec un `request_id` ; une nouvelle soumission donne la même session de groupe), et le système lui crée une nouvelle session de groupe à partir du modèle ; chaque personne peut en avoir au plus `max_open_per_guest` (de 1 à 20) ouvertes en même temps. Le modèle utilisé par l’entrée doit autoriser les invités, et son périmètre de membres ne peut pas être `inherit`. `auth_methods` détermine les méthodes de connexion possibles pour les invités (`oauth`, `password`, `self_register`, `did_login`) ; toutes sont désactivées par défaut, et les invités anonymes ne sont pas acceptés.

MessageHub fournit une page des invités `/messagehub/guest?group=<DID du groupe>&session=<id de la session de groupe>`, où les invités participent à la session de groupe après s’être connectés.

### Connexion des clients par l’application

Si le client est déjà un utilisateur de votre application (avec votre propre système de comptes), l’application peut lui émettre directement des identifiants de connexion, sans qu’il ait à s’inscrire de nouveau :

1. Le propriétaire de l’instance d’application active l’interrupteur « Connexion du client via cette application » dans la page de détails de l’application du Desktop (l’interface est `apps.app_login.set { app_instance_id, enabled }` de control-panel, et seul le propriétaire peut le modifier). Il est désactivé par défaut ; tant qu’il l’est, l’émission est refusée avec le motif `zone_method_disabled` et le détail `app_login_disabled`. Désactiver l’interrupteur met fin à toutes les sessions de connexion ouvertes par cette application.
2. Le backend de l’application appelle `user.app_login.issue` de control-panel avec sa propre identité de service :

   | Paramètre | Signification |
   | --- | --- |
   | `kind` | `code` (par défaut, un code de connexion à usage unique valable 10 minutes) ou `link` (un lien client valable 48 heures ; exige `resource`) |
   | `external_account_id` | L’identifiant du client dans votre système, de 1 à 256 caractères ; le système n’en conserve qu’une empreinte. Un même identifiant correspond toujours au même compte Limited, créé à la première émission |
   | `show_name` | Le nom affiché lors de la création d’un nouveau compte |
   | `resource` | La session de groupe dans laquelle l’inviter : `{ "kind": "group_session", "group_did", "session_id", "title" }`, avec une invitation au nom du propriétaire de l’application |
   | `return_path` | Où aller après la connexion ; doit être un chemin commençant par `/` |

   Limited est le type de compte qui a le moins d’autorisations ; sa session de connexion est une session restreinte, qui ne peut appeler que les méthodes explicitement ouvertes ; voir [Autorisations et confidentialité](../../doc/fr/permission-and-privacy.md#sessions-restreintes). Chaque instance d’application peut émettre au plus 60 fois par minute.
3. Remettre les identifiants au client :
   - Code de connexion : sur la page propre à l’application, appelez `auth.app_login.exchange { code, nonce, return_path }` (sans connexion préalable ; au plus 30 fois par minute par adresse d’origine), récupérez `callback_url` et redirigez vers cette adresse ; la connexion s’effectue et l’on revient au `return_path` sous le sous-domaine de l’application. Réessayer avec le même `nonce` donne le même résultat ; échanger un code déjà utilisé avec un autre `nonce` est refusé.
   - Lien client : de la forme `https://<domaine de la Zone>/sso/invite/<id>#s=<secret>`, il s’ouvre sur le domaine racine de la Zone, et `return_path` est un chemin sous ce domaine racine (par exemple la page des invités). Le client peut entrer par ce lien autant de fois qu’il le veut jusqu’à son expiration ; une fois que le client a défini un mot de passe, ouvrir de nouveau le lien demande ce mot de passe.

Le SDK TypeScript fournit les fonctions correspondantes : `issueAppLoginCode` et `issueAppCustomerLink` pour le backend, `loginByAppAccessToken` ou `completeAppAccessTokenLogin` (échange et redirection) pour les pages.

## Exemples

- Le cas du groupe d’assistance dans `src/apps/sys_test/` (l’application intégrée `buckyos-systest`) : la carte `support_group` de la page crée un groupe (modèle `support`, session de groupe nommée, annonce du groupe, et le `GET /support/panel` de l’application déclaré comme panneau), et le backend génère un lien client de 48 heures avec l’identité de service de l’application. Le code source est dans `support_group.ts` (backend) et `web/src/support_group.ts` (page).
- `test/test_msg_center/group_ext_sample/` : un fichier minimal par sorte d’extension. `setup_group.ts` crée le groupe et enregistre les secrets de hook, `hook_server.ts` contient la vérification de signature et les règles d’autorisation, `panel/index.html` est la page du panneau, et `app_backend.ts` montre le flux par code de connexion de la connexion des clients par l’application.

## Débogage

- Vérifier que la configuration est bien écrite : `group.get_config`, `group.list_sessions`. Quand une écriture échoue, le motif d’erreur indique l’élément en cause, par exemple `invalid-panel-decl:untrusted-origin:<id>`, `invalid-hook-binding`, `invalid-group-limits`, `unsupported-required-feature:<valeur>`, `guests-require-named-restricted-session`.
- Vérifier si quelqu’un peut faire quelque chose : `group.check_access { group_did, session_id, action }`, où `action` vaut `session.read`, `session.post` ou un nom de capacité ; l’appel renvoie `allowed` et `reason`.
- Quand un hook refuse, regardez le motif : `hook-denied` signifie que le service a répondu par un refus ; `hook-unavailable` signifie que le service était indisponible (adresse injoignable, délai dépassé, redirection, ou réponse non 2xx du service après un échec de vérification de signature). Vérifiez d’abord que le nœud qui exécute msg-center peut joindre l’adresse `service`, puis que le service utilise le dernier secret.
- Un panneau affiche « Ce panel n’est pas disponible. » : vérifiez que l’application tourne et que `entry_url` s’ouvre directement dans un navigateur ; si la page demande une connexion, ouvrez d’abord l’application seule pour vous connecter.
- Supprimer le groupe après les tests : `group.delete { group_did }` ; seul le propriétaire du groupe peut le supprimer.
- La CLI `buckyos` n’a pas de commandes liées aux groupes ; pour déboguer, appelez directement msg-center avec un client kRPC, en vous inspirant de `test/test_msg_center/group_ext_sample/common.ts`.

## Implémentation

- `src/frame/msg_center/src/group_types.rs` : configuration de groupe, règles de session de groupe, limites, déclarations de panneaux, liaisons de hooks et leur validation, restriction des clients
- `src/frame/msg_center/src/group_service.rs` : les méthodes `group.*` : création de groupe, modification de configuration, changement des secrets de hook, appel des hooks, contrôle d’accès, entrée des invités, détermination de l’acteur et du client
- `src/frame/msg_center/src/owner_session.rs` : extraction de l’appelant et de l’identifiant d’application depuis le jeton de session
- `src/frame/msg_center/src/msg_center.rs` : traitement des messages de groupe par `msg.post_send` (`to_session`)
- `src/frame/msg_center/src/group_http.rs`, `group_remote.rs`, `group_sync.rs` : accès et synchronisation entre Zones
- `src/kernel/buckyos-api/src/group_hook.rs` : signature des hooks, vérification et génération des secrets
- `src/kernel/buckyos-api/src/app_availability.rs` : l’identifiant d’application dans le jeton de session (`appid`)
- `src/kernel/buckyos-api/src/rbac_config.rs` : le droit de créer des groupes (`obj://msg-center/group`)
- `src/rootfs/etc/boot_gateway.yaml` : la vérification de connexion et la redirection de la passerelle pour les sous-domaines d’application (qui concernent les adresses des panneaux et des hooks)
- `src/frame/control_panel/src/app_login.rs` : la connexion des clients par l’application (`user.app_login.issue`, `auth.app_login.exchange`, `apps.app_login.*`)
- `src/frame/control_panel/src/exclusive_invite.rs` : liens clients et validation de `return_path`
- `src/kernel/buckyos-api/src/hybrid_sso.rs` : durée de validité et fréquence d’émission des codes de connexion et des liens clients
- `src/frame/desktop/src/app/messagehub/extensions/` : l’hôte des panneaux de MessageHub (iframe, paramètres de requête, origines de confiance, délai de chargement) et l’affichage des informations d’extension
- `src/frame/desktop/src/app/messagehub/guest/` : la page des invités
- `src/frame/desktop/src/app/messagehub/datamodel/sessionApi.ts` : les fonctions de MessageHub qui appellent les interfaces de groupe
- `src/frame/desktop/src/app/app-service/pages/DetailPage.tsx` : l’interrupteur « Connexion du client via cette application »
- `../buckyos-websdk/src/app_login.ts` : les fonctions du SDK pour la connexion des clients par l’application
- `src/apps/sys_test/support_group.ts`, `src/apps/sys_test/web/src/support_group.ts` : l’exemple de groupe d’assistance
- `test/test_msg_center/group_ext_sample/` : exemples minimaux

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Self-Host Group v2](../../design/message_hub/Self-Host-Groupv2.md)
- [Architecture des extensions d’application des groupes auto-hébergés de BuckyOS](<../../design/message_hub/BuckyOS Self-host Group的应用扩展架构设计.md>)
- [Étendre le groupe auto-hébergé](../../design/sdk/扩展self-host-group.md)
- [Conception des Session Only Member](<../../design/message_hub/Session Only Member 设计.md>)
