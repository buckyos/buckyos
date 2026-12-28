<!-- source: doc/zh_CN/permission-and-privacy.md blob: 797daf235fbf2cfa05ed3144c825ccb2c147a056 -->
# Autorisations et confidentialité

Cet article explique comment BuckyOS répond à deux questions : qui a envoyé une requête et a-t-elle le droit d’agir ; où sont stockées les données des utilisateurs, qui peut les lire et ce qui sort de la Zone. Il s’adresse aux ingénieurs qui écrivent des applications ou des services système sur BuckyOS, ou qui doivent évaluer la sécurité d’une Zone. Après lecture, vous saurez : quels types d’identité existent dans une Zone, comment verify-hub émet et rafraîchit les jetons de session, d’où vient la politique RBAC, comment elle s’applique et avec quel délai, en quoi diffèrent les autorisations du propriétaire, des utilisateurs ordinaires, des Agents, des applications et des appareils, et où passent les limites des données des utilisateurs à l’intérieur et à l’extérieur de la Zone. Pour l’identité, la connexion et le RBAC dans BuckyOS, cet article fait référence ; les autres articles ne traitent que de ce qui les concerne.

## Approche générale

Toute requête dans une Zone (le cloud logique formé par un ensemble d’appareils appartenant à un utilisateur) doit finalement répondre à quatre questions :

- Qui agit : quel utilisateur, appareil ou Agent la requête représente (`sub`, souvent appelé userid dans le code) ;
- Par quel moyen : quelle instance d’application ou quel service système (la cible de la session, target) ;
- Sur quelle ressource : un chemin de ressource, par exemple `obj://config/users/alice/profile` ;
- Avec quelle action : `read`, `write`, `create`, `delete`, `list`, `subscribe`, etc.

BuckyOS découpe cela en trois couches :

1. L’identifiant d’identité : le jeton de session émis par verify-hub (le service du noyau de connexion unifiée et d’émission des jetons de session), qui est un JWT.
2. La racine de confiance : chaque service détient un ensemble de clés publiques de confiance (celles de verify-hub, du propriétaire et de l’appareil local, tirées de la configuration de démarrage de la Zone) et vérifie les signatures localement, sans interroger verify-hub à chaque fois.
3. L’autorisation : le RBAC (contrôle d’accès fondé sur les rôles) prend d’abord une décision à gros grain, puis chaque service prend une décision fine selon son propre modèle de données, par exemple les ACL par chemin pour les fichiers ou l’appartenance pour les espaces de travail.

```mermaid
sequenceDiagram
    participant C as Client ou service
    participant V as verify-hub
    participant S as Service cible
    C->>V: Connexion (mot de passe, assertion signée, invitation, OAuth...)
    V-->>C: Jeton de session (15 minutes) + jeton de rafraîchissement (7 jours)
    C->>S: Requête, avec le jeton de session
    S->>S: Vérification de la signature avec les clés de confiance, contrôle de la cible, de l’usage, de la Zone
    S->>S: RBAC : dimension application ET dimension utilisateur
    S->>S: ACL propres au service
    S-->>C: Résultat
```

La politique RBAC est elle-même une donnée de system-config (la source de vérité KV de la Zone), générée par l’ordonnanceur à partir de l’état courant de la Zone. Créer un utilisateur, installer une application ou créer un Agent modifie le résultat des autorisations, sans règles à entretenir à la main.

## Identité : les types de principaux d’une Zone

| Principal | Identifiant | Où se trouve la clé privée | Comment il obtient une session |
| --- | --- | --- | --- |
| Propriétaire | Le DID du propriétaire ; `root` dans le RBAC | Conservée par le propriétaire lui-même ; n’entre jamais dans le stockage de la Zone | Ne se connecte pas directement ; au quotidien, le propriétaire utilise le compte administrateur créé lors de l’activation |
| Utilisateurs (Admin, User, Limited) | `user_id`, l’enregistrement du compte étant dans `users/<user_id>/settings` | En général aucune ; ils se connectent avec un mot de passe ou une identité externe | Mot de passe, OAuth, connexion fédérée par DID, invitation |
| Visiteurs externes (External) | Un DID sans compte dans cette Zone | Dans sa propre Zone ou chez son fournisseur d’identité | Connexion fédérée par DID, assertion inter-Zones, invitation d’accès |
| Visiteurs anonymes | Aucun | Aucune | Pas besoin de session ; accès au contenu public seulement |
| Appareils | Nom de l’appareil et DID de l’appareil | Sur le disque local de l’appareil | Signent une assertion de connexion avec la clé privée de l’appareil |
| Services système | `system:<service_id>` | Aucune ; ils empruntent la clé privée de l’appareil où ils s’exécutent | L’appareil signe pour eux une assertion de connexion à usage unique |
| Applications | `app:<app_id>` ; une instance est `<app_id>@<owner_user_id>` | Aucune ; elles empruntent la clé privée de l’appareil où elles s’exécutent | Comme ci-dessus ; le sujet de la session est l’utilisateur qui a installé l’application |
| Agents | Le DID de l’Agent | Générée à la création ; la clé publique figure dans le document DID de l’Agent | Signent une assertion de connexion avec la clé privée de l’Agent |

Pour la résolution et la vérification des DID et des documents DID, voir [Couche protocolaire : l’Internet libre](protocol-open-internet.md).

`root` n’est pas un compte qui peut se connecter. `users/root/settings` sert seulement à désigner le propriétaire de la Zone, et verify-hub refuse d’émettre la moindre session pour `root`. Les opérations qui exigent le plus haut privilège, comme la réécriture de la configuration de démarrage de la Zone, sont signées directement avec la clé privée du propriétaire. Au quotidien, le propriétaire utilise le premier compte administrateur créé lors de l’activation ; son `user_id` est enregistré dans `system/zone_owner_user_id`. En cas d’oubli du mot de passe, le propriétaire peut signer avec sa clé privée une assertion sudo à usage unique et la transmettre à `sudo_by_jwt` de verify-hub. La session sudo obtenue lui permet de réinitialiser son mot de passe sans connaître l’ancien (voir la section sur sudo ci-dessous).

### Contenu d’un jeton de session

verify-hub signe les jetons avec sa propre clé privée (stockée dans system-config sous `security/verify-hub/key`) ; le `kid` de l’en-tête JWT est `verify-hub`. Les déclarations (claims) qui intéressent les services sont :

| claim | Signification |
| --- | --- |
| `iss` | Toujours `verify-hub` |
| `sub` | Le sujet : un `user_id`, un nom d’appareil ou un DID d’Agent ; pour External, `sub` est son DID |
| `principal_kind` | `user`, `device`, `app`, `system`, `agent` |
| `target_kind` et les champs de cible | Une cible application porte `appid`, `app_instance_id`, `app_owner_user_id` ; une cible système porte l’identifiant du service |
| `token_use` | `session` (jeton de session) ou `refresh` (jeton de rafraîchissement) |
| `zone` | Le DID de la Zone qui l’a émis |
| `auth_method` | La méthode de connexion, comme `password`, `oauth`, `did_federation` |
| `restricted`, `scopes` | Les limites d’une session restreinte ; voir plus bas |
| `external` | Le sujet est External |
| `sudo` | Session à privilèges élevés |
| `exp` | Date d’expiration |

Les services vérifient la signature dans `BuckyOSRuntime` (`verify_trusted_session_token`) ; outre la signature et l’expiration, ils contrôlent l’émetteur et l’usage du jeton. Un jeton qui porte `zone` doit avoir été émis par cette Zone ; le jeton d’une Zone n’est donc pas valable dans une autre.

La cible fait partie du jeton. Le jeton qu’un utilisateur obtient en se connectant à une application n’est valable que pour cette instance d’application ; l’application ne peut pas s’en servir pour se faire passer pour le panneau de configuration (le service de panneau de configuration du système). L’interface `verify_token` contrôle aussi la cible attendue par l’appelant.

### Paires de jetons et rafraîchissement

Une connexion donne une paire de jetons : un jeton de session de 15 minutes et un jeton de rafraîchissement de 7 jours. Tous les jetons dérivés d’une même connexion forment une famille de sessions, enregistrée localement par verify-hub dans `data/var/verify-hub/sessions.db` ; la base ne stocke pas les jetons en clair.

- Chaque rafraîchissement échange la paire contre une nouvelle, et l’ancien jeton de rafraîchissement devient invalide. Si un jeton de rafraîchissement remplacé est présenté à nouveau dans les 35 secondes, la même nouvelle paire est renvoyée, pour tolérer les nouvelles tentatives réseau ; présenté au-delà, il est considéré comme volé et toute la famille de sessions est révoquée immédiatement.
- Chaque rafraîchissement revérifie : si le compte est toujours Active, si le type de compte a changé, si la source, comme une invitation, est toujours valable, et si l’application est toujours ouverte à cet utilisateur. Cette revérification ne peut que restreindre les autorisations, jamais les élargir : après qu’un utilisateur est rétrogradé en Limited, le rafraîchissement suivant donne une session restreinte ; après une promotion, il doit se reconnecter pour obtenir les nouvelles autorisations.
- Les familles de sessions établies par connexion fédérée par DID ou par assertion inter-Zones durent au plus 30 jours ; ensuite, il faut se reconnecter.
- Après la suspension d’un compte, la révocation d’une invitation ou la déconnexion de l’utilisateur, les jetons de session déjà émis restent utilisables jusqu’à leur expiration, soit au plus environ 15 minutes.

verify-hub est un service à instance unique ; `sessions.db` n’existe que sur le nœud où il s’exécute et n’est pas synchronisé entre plusieurs OOD. En mode WAL, la validation des transactions n’attend pas une synchronisation distincte sur disque. Les rafraîchissements ne s’accumulent donc pas quand le disque est occupé. Une coupure de courant peut faire perdre les derniers rafraîchissements. Au prochain refus, les clients qui ont reçu ces nouveaux jetons doivent se reconnecter. Les services système le font automatiquement avec la clé privée de l’appareil.

### Méthodes de connexion

| Méthode | Pour | Points clés |
| --- | --- | --- |
| Mot de passe | Comptes de la Zone | Le serveur ne stocke que l’empreinte du mot de passe calculée par le navigateur ; à la connexion, le client soumet l’empreinte de cette empreinte et d’un nonce horodaté, et chaque nonce ne peut servir qu’une fois |
| Assertion de connexion signée (`login_by_jwt`) | Appareils, services système, services d’application, Agents | Un JWT de courte durée signé par une clé de confiance comme la clé privée d’un appareil ou d’un Agent ; chacun ne peut servir qu’une fois |
| Invitation exclusive | Comptes créés à l’avance par un administrateur | Le lien d’invitation porte un secret à usage unique ; il peut être révoqué et renvoyé |
| Inscription libre | Visiteurs venus par un point d’entrée de partage ouvert | Disponible seulement si le point d’entrée de partage l’autorise ; ne peut créer que des comptes Limited ; limitée en débit à la fois par adresse d’origine et pour toute la Zone |
| OAuth externe (comme Google) | Comptes de la Zone liés à un compte externe ; visiteurs externes invités | Les fournisseurs sont enregistrés par l’administrateur dans les paramètres SSO ; un compte lié obtient une session ordinaire, un invité une session External |
| Connexion fédérée par DID | Utilisateurs d’une autre Zone | Le navigateur va dans la Zone d’origine de l’utilisateur pour confirmer son identité ; la Zone d’origine émet un code à usage unique de 60 secondes, avec PKCE, que le verify-hub de cette Zone échange |
| Assertion inter-Zones | Un service d’une autre Zone, pour le compte de son utilisateur ou de son Agent | Voir « Entre Zones » plus bas |
| Connexion par l’application | Une application qui connecte ses propres clients externes | L’application obtient un code de connexion à usage unique auprès du panneau de configuration et l’échange contre une session d’un compte Limited |

Les paramètres SSO de la Zone sont stockés dans `system/sso/settings` : on peut y enregistrer des fournisseurs OAuth, et désactiver l’inscription libre et la connexion par DID.

Quand un utilisateur ouvre une application dans le Desktop (interface web), le panneau de configuration utilise la session courante de l’utilisateur pour émettre une nouvelle session pour cette instance d’application (`delegate_user_session`). Cette émission passe elle aussi par le contrôle de disponibilité de l’application.

### sudo : élévation de courte durée

Les opérations sensibles exigent une session sudo. L’utilisateur saisit à nouveau son mot de passe, et verify-hub émet un jeton de session avec `sudo: true`, valable 3 minutes par défaut et 30 minutes au plus, sans jeton de rafraîchissement ; `aud` permet d’en restreindre l’usage. Lors du contrôle RBAC, c’est seulement quand les autorisations propres de l’utilisateur ne suffisent pas qu’un second contrôle est fait avec le principal `su_<user_id>`. Les comptes Limited ne peuvent pas utiliser sudo.

Le compte du propriétaire peut aussi utiliser `sudo_by_jwt` sans mot de passe. Le portefeuille signe une assertion avec la clé privée du propriétaire. Il fixe `iss` à `root`, `purpose` à `sudo`, `sub` à la valeur de `system/zone_owner_user_id`, `zone` au DID de la Zone locale et `appid` à la cible voulue. L’assertion reste valable 5 minutes au maximum et chaque `jti` ne peut servir qu’une fois. verify-hub vérifie la signature avec la clé publique du propriétaire dans ZoneDocument, contrôle ces champs et émet la même session sudo avec la méthode de connexion `assertion`. Il rejette les autres comptes, les autres Zones et les signatures d’appareils. `login_by_jwt` refuse aussi ces assertions. En cas d’oubli, le portefeuille utilise cette méthode pour remplacer le mot de passe du compte par celui du portefeuille.

Le panneau de configuration exige sudo pour installer, mettre à niveau, restaurer une version précédente ou désinstaller une application. Ces opérations exigent aussi les droits d’administration de la Zone. Il faut sudo pour changer son mot de passe ou, pour un administrateur, réinitialiser celui d’un autre utilisateur. Seul le propriétaire peut modifier le mot de passe de son compte propriétaire. Il faut aussi sudo pour modifier le domaine de la Zone, accéder aux fichiers de l’hôte sous « cet ordinateur » ou monter des répertoires locaux dans Fichiers (deux opérations réservées au propriétaire), et écrire dans `system/buckyos_dev_config`.

### Sessions restreintes

Les sessions des comptes Limited et d’External portent `restricted: true` et un ensemble de `scopes`. Les services refusent les sessions restreintes par défaut (`session_kind_not_allowed`) ; seules les méthodes explicitement ouvertes les acceptent, et l’ouverture exige le scope correspondant :

| scope | Ce qu’il ouvre |
| --- | --- |
| `account_self` | Les paramètres de l’utilisateur (lecture seule), son profil, ses contacts, le changement de mot de passe, l’état du bureau |
| `msg_group` | Les groupes et conversations de MessageHub |
| `aiworkspace` | Les espaces de travail IA auxquels l’accès a été accordé |
| `homestation` | La lecture et les commentaires dans HomeStation |
| `aicc` | Les appels d’IA, le quota de l’utilisateur |
| `msg_inbox` | Uniquement pour la livraison de messages entre Zones |
| `aiworkspace_list` | Uniquement pour lister les espaces de travail IA que le DID a rejoints dans d’autres Zones |

Les sessions Limited portent les cinq premiers scopes. Une connexion External ordinaire accorde `msg_group`, `aiworkspace` et `homestation`. Les sessions émises sur assertion inter-Zones sont limitées au service cible. Dans system-config, les comptes restreints peuvent seulement lire leurs propres `settings` et lire et modifier leur propre `profile`. Les sessions External ne peuvent rien lire. Une session émise pour une application hérite des limites de la session restreinte d’origine.

### Le rôle de la passerelle dans la connexion

Pour le domaine d’une application (`<app>.<zone>`), la passerelle (voir [Noyau : cyfs-gateway](kernel-gateway.md)) vérifie seulement que le navigateur porte un état de connexion pour cette application. La règle est `check_oauth` dans `src/rootfs/etc/boot_gateway.yaml` : les applications qui autorisent l’accès anonyme sont laissées passer directement ; pour les autres, le cookie `buckyos_session_token` doit être une session d’utilisateur ordinaire émise par verify-hub (`principal_kind` vaut `user`, `token_use` vaut `session`, pas sudo) dont la cible est exactement cette instance d’application (`appid`, `app_instance_id` et `app_owner_user_id` doivent tous correspondre). Sinon, le navigateur est redirigé vers `https://sys.<zone>/login?redirect_url=...` et revient à la page d’origine après connexion.

La passerelle ne fait pas de RBAC : les chemins de services comme `/kapi/<service>` sont transférés tels quels, et les autorisations sont décidées dans les services ; la liste `block_services`, qui permet de bloquer des services par application, est actuellement toujours vide. La passerelle supprime des requêtes externes les en-têtes falsifiés comme `X-Cyfs-Rtcp-Device` ; c’est seulement pour le trafic entré par un tunnel rtcp (voir [rtcp : TLS fondé sur les DID](rtcp.md)) que la passerelle écrit le véritable appareil pair.

### Disponibilité des applications : qui peut se connecter à une application

La disponibilité d’une application (« Qui peut l’utiliser ? » dans les paramètres de l’application, sur le Desktop) répond à « cet utilisateur peut-il découvrir cette instance d’application, s’y connecter et l’utiliser ». Elle est contrôlée quand verify-hub émet et rafraîchit les jetons :

- L’utilisateur qui a installé l’application peut toujours l’utiliser ; l’installateur comme l’utilisateur doivent être des comptes Active.
- Les autres ne peuvent pas l’utiliser par défaut. L’installateur peut autoriser ou refuser par utilisateur, par groupe de type d’utilisateur (`admins`, `users`, `limited`) ou par groupe d’utilisateurs du système maintenu par les administrateurs (`group:<id>`) ; les règles visant un utilisateur précis sont prioritaires.
- Autoriser le groupe `guest` revient à autoriser l’accès anonyme ; la passerelle n’exige alors plus de connexion pour cette application.
- La politique est stockée dans `services/control_panel/app_availability/policies/<app_instance_id>`, et chaque modification fait aussi l’objet d’un enregistrement d’audit.
- Les applications système intégrées comme MessageHub et HomeStation sont ouvertes à tous les comptes valides.

### Entre Zones

Il existe deux chemins entre deux Zones, et tous deux respectent la règle « les jetons ne traversent pas les Zones » : un jeton de l’autre Zone n’est valable que dans cette Zone.

- La connexion fédérée par DID dans le navigateur (voir le tableau ci-dessus). Une fois que l’utilisateur a donné son accord, la Zone d’origine enregistre ce consentement (`users/<id>/federation_app_consents`) ; les seules informations de profil transmises à l’autre partie sont le DID, le nom affiché et l’avatar.
- Les assertions inter-Zones entre services. Un service de la Zone source signe avec la clé privée de l’appareil local une assertion : « l’appareil D, agissant pour le principal P, veut accéder au service S de la Zone cible », valable 60 secondes au plus. Le verify-hub de la Zone cible (`login_by_cross_zone_assertion`) vérifie d’abord que l’appareil peut agir pour ce principal (le principal l’a signée lui-même, le document du principal liste cet appareil, ou l’appareil appartient à la Zone d’origine du principal), puis émet une session de sa propre Zone. La liste blanche comprend `msg-center`, `homestation`, `aiworkspace` et `aicc`. Les trois premiers utilisent des sessions External. Pour `aiworkspace`, le seul scope est `aiworkspace_list`. La page d’accueil des espaces de travail trouve les autres Zones grâce aux consentements de connexion par DID enregistrés par l’utilisateur. Chaque Zone vérifie que l’utilisateur est toujours membre. Il faut toujours se connecter à cette Zone pour ouvrir un espace de travail. Pour `aicc`, la Zone cible n’émet une session de compte qu’à un DID de l’autre Zone déjà lié à un compte local, avec le seul scope `aicc`. Pour les requêtes passant par un tunnel rtcp, l’appareil pair du tunnel et celui de l’assertion doivent aussi appartenir à la même Zone.

## Autorisation : RBAC

### Modèle

Le RBAC repose sur Casbin ; une politique se compose de deux sortes de lignes :

```text
p, <principal ou rôle>, <motif de ressource>, <action>, allow|deny
g, <principal>, <rôle>
```

- Un motif de ressource peut contenir des variables. Quand une variable porte le même nom que le sujet de la règle, elle est liée au principal qui fait la requête. Par exemple, `p, users, obj://config/users/{users}/*, read, allow` ne permet à `bob` de lire que `obj://config/users/bob/*`. Les principaux des applications et des services système portent un préfixe (`app:`, `system:`), et les variables s’y lient de la même façon.
- Une action peut s’écrire sous forme d’expression régulière (`read|write`) ; `all` correspond à n’importe quelle action.
- Les règles ont une priorité selon leur ordre d’apparition : la première règle qui correspond décide du résultat, et si aucune ne correspond, l’accès est refusé. C’est pourquoi les `deny` explicites sont écrits en premier.

Une décision doit franchir deux contrôles : d’abord un contrôle avec la cible (`app:<app_id>` ou `system:<service_id>`), puis un contrôle avec `sub` ; l’accès n’est accordé que si les deux passent. Quand la session est sudo et que l’utilisateur seul ne passe pas, un contrôle supplémentaire est fait avec `su_<user_id>`. C’est « l’intersection des deux principaux » : une application système très puissante ne peut pas faire dépasser à un utilisateur ordinaire ses propres autorisations, et un administrateur qui utilise une application ordinaire n’obtient pas non plus d’autorisations de niveau système.

Les ressources sont exprimées par des URL d’objet unifiées. Préfixes de ressources courants :

| Ressource | Exemple |
| --- | --- |
| Clés de system-config | `obj://config/users/alice/profile` |
| Système de fichiers (DFS) | `obj://dfs/<path>`, même ressource que `cyfs:///<path>` |
| Buckets | `obj://bucket/user/<app_id>/<owner>/<name>/<key>` |
| MessageHub | `obj://msg-center/inbox/<addr>`, `obj://msg-center/owners/<did>/contacts` |
| Espaces de travail IA, HomeStation | `obj://aiworkspace/<ws_id>`, `obj://homestation/home/<user>` |
| Objets propres d’un Agent | `obj://<agent-host>/...` |
| Exécuteurs de commandes sur les nœuds | `obj://node/<node_id>/executor/<profile>` |

Les différentes écritures d’une même ressource sont normalisées avant le contrôle (`ObjectUrl::rbac_resource_key`) ; changer d’écriture ne permet donc pas d’élargir ses autorisations, et les paramètres de requête de l’URL ne participent pas au contrôle.

### D’où vient la politique

La politique complète est assemblée à partir de deux parties :

1. La politique par défaut intégrée : `DEFAULT_RBAC_MODEL` et `DEFAULT_RBAC_POLICY` dans `src/kernel/buckyos-api/src/rbac_config.rs`, qui expriment les autorisations stables des rôles et sont mises à jour avec les binaires.
2. La partie dynamique : `system/rbac/policy` dans system-config, régénérée par l’ordonnanceur (`update_rbac`) à partir de l’état courant de la Zone. Elle indique seulement à quel rôle appartient chaque principal réel, plus un petit nombre de règles qui doivent viser des principaux individuels.

Ce que génère l’ordonnanceur comprend :

- Chaque compte Active rejoint `admin`, `users` ou `limited` selon son type, et un principal sudo `su_<user_id>` est également généré (Admin rejoint `su_admin`, User rejoint `su_users`) ; les groupes d’utilisateurs du système auxquels appartient le compte génèrent `group:<id>` ;
- Les OOD (les nœuds qui hébergent les services centraux) rejoignent `ood`, et les nœuds de service ordinaires rejoignent `node` ;
- Tous les services système rejoignent `kernel` (voir « Rôles » plus bas), et les applications rejoignent `app` ;
- Pour chaque Agent, un ensemble de règles qui le visent individuellement : sa propre boîte aux lettres, ses propres objets, son propre sous-arbre de configuration, et l’accès en lecture seule du propriétaire à ses objets ;
- À quels Agents sont accordés les exécuteurs de commandes des nœuds.

Le début de la partie dynamique tel qu’on le lit sur une Zone de développement locale :

```text
g, alice, users
g, su_alice, su_users
g, devtest, admin
g, su_devtest, su_admin
g, ood1, ood
g, system:verify-hub, kernel
g, app:text-editor.buckyos.bns.did, app
```

Ne modifiez pas `system/rbac/policy` à la main : l’ordonnanceur la régénère à partir de l’état de la Zone à chaque tour.

### Rôles

| Rôle | Qui | Autorisations |
| --- | --- | --- |
| `root`, `su_admin` | Le propriétaire ; un administrateur après sudo | Toutes les ressources |
| `admin` | Comptes administrateurs | Lire la configuration système et les informations de démarrage, gérer ses propres données, modifier quelques paramètres au niveau de la Zone comme les paramètres d’IA et la confiance envers les éditeurs ; peut lister, lire et gérer tous les buckets, mais ne peut pas écrire dans les buckets des autres ni les supprimer |
| `users` | Comptes ordinaires | Lire et écrire son propre sous-arbre de configuration, ses propres messages, sa propre HomeStation ; lire les informations des services |
| `su_users` | Comptes ordinaires après sudo | Aucune politique supplémentaire |
| `limited` | Comptes Limited | Seulement lire ses propres paramètres, lire et écrire son propre profil et ses contacts, utiliser l’IA |
| `group:<id>` | Groupes d’utilisateurs du système | Aucune politique ; seulement une étiquette référencée par la disponibilité des applications et les autorisations sur les ressources |
| `kernel` | Services du noyau | Toutes les ressources, sauf quelques enregistrements réservés au propriétaire |
| `system`, `frame` | Services système, services de cadre | `system` : tout sauf les chemins liés à la sécurité ; `frame` : seulement sa propre configuration de service et une lecture seule globale |
| `app` | Applications | Seulement leur propre sous-arbre de configuration et leurs propres buckets |
| `agent`, `agent_runtime`, `agent_read_write`, `agent_read_only` | Les Agents et leur runtime | Voir « Agent » plus bas |
| `ood`, `node` | Appareils | Voir « Autorisations des appareils » plus bas |

Le compte quotidien d’un administrateur a des autorisations limitées : il ne peut pas modifier la politique RBAC elle-même ni lire la configuration des autres ; la création d’utilisateurs, le changement de type et le changement de mot de passe passent tous par les méthodes métier du panneau de configuration, qui les valide puis écrit avec son identité de service. Quand il faut davantage de privilèges, on utilise sudo.

L’ordonnanceur traite actuellement tous les services système enregistrés sous `services/` comme des services de classe noyau et les place dans le groupe `kernel` de la partie dynamique. Dans les déploiements actuels, les services de cadre comme MessageHub, AiWorkspace et HomeStation détiennent donc en réalité les autorisations de `kernel`, et les règles plus étroites que la politique par défaut prévoit pour `frame` et `system` n’ont en pratique aucun effet : les quelques refus explicites du groupe `frame` existent aussi dans le groupe `kernel`.

### Prise d’effet et délais

Chaque processus de service maintient un évaluateur RBAC dans `BuckyOSRuntime`, reconstruit seulement quand le texte de la politique change. La politique est lue via le client system-config, et les clés de préfixe `system/rbac/` et `services/` sont mises en cache 10 secondes.

- Les autorisations nouvellement accordées prennent effet presque immédiatement : quand un contrôle échoue, le processus invalide le cache, relit une fois la politique et refait le contrôle ; ces relectures forcées ont lieu au plus une fois par seconde pour tout le processus.
- Les autorisations révoquées prennent effet au bout d’environ 10 secondes au plus : tant que le cache n’a pas expiré, les autorisations de l’ancienne politique restent valables.
- Pour l’effet de la suspension d’un compte sur les jetons, voir plus haut : les nouvelles connexions et les rafraîchissements sont refusés immédiatement, et les jetons de session déjà émis subsistent au plus environ 15 minutes.

Les clés publiques de confiance sont lues dans la configuration de démarrage au lancement du service, puis rafraîchies dans la boucle de maintien en vie ; après une modification de la configuration de démarrage de la Zone (par exemple si verify-hub change de clé), les services doivent se rafraîchir ou redémarrer pour reconnaître la nouvelle clé. La rotation des clés n’est pas prise en charge actuellement.

### Après le RBAC : les contrôles dans les services

Le RBAC répond seulement à « ce type de principal peut-il toucher ce type de ressource ». Si le RBAC refuse, le service ne va pas plus loin ; si le RBAC autorise, cela ne veut pas dire que le service autorise. Chaque service a ses propres règles :

- nfs-server (le service de fichiers) décide selon les ACL par chemin ; voir « Confidentialité » plus bas ;
- Les buckets décident selon les autorisations du bucket et les jetons de capacité commençant par `bkt_` ;
- MessageHub lie les boîtes aux lettres et les contacts au sujet du jeton, et un Agent ne peut lire que les conversations du propriétaire ;
- Les espaces de travail IA décident selon les membres, les invitations et les autorisations de l’espace de travail ;
- HomeStation décide selon le public de chaque contenu (voir [Couche protocolaire : (Agent) Content Network](protocol-content-network.md)).

Deux composants du noyau échappent à ces contrôles : le point d’entrée HTTP `/kapi/kevent/*` de kevent (la notification d’événements du noyau) n’exige pas de jeton, et kmsg (la file de messages du noyau) ne contrôle ni le jeton ni les autorisations de l’appelant ; on peut aussi y accéder par le point d’entrée externe de la Zone. Les événements et les messages de file ne doivent donc pas contenir de données sensibles ; voir [Flux du noyau : kevent et kmsg](flow-kevent-kmsg.md).

> **Prévu :** autorisation des abonnements aux événements par objet : s’abonner aux événements d’un objet exige l’autorisation `subscribe` sur cet objet ; `read` n’inclut pas `subscribe`.

## Différences d’autorisations selon le type d’utilisateur

| | Admin | User | Limited | External | Anonyme |
| --- | --- | --- | --- | --- | --- |
| Enregistrement de compte | Oui | Oui | Oui | Non | Non |
| Rôle RBAC | `admin` | `users` | `limited` | Aucun | Aucun |
| Session | Ordinaire | Ordinaire | Restreinte, cinq scopes | Restreinte selon la méthode de connexion et la cible | Aucune |
| sudo | `su_admin`, toutes les ressources | `su_users`, pas d’autorisations supplémentaires | Non | Non | Non |
| Gérer les utilisateurs, installer des applications | Oui | Non | Non | Non | Non |
| Applications utilisables | Celles qu’il a installées, plus celles que d’autres lui ouvrent | Celles que leur installateur lui ouvre | Celles que leur installateur lui ouvre | Celles auxquelles il est invité | Celles qui autorisent l’accès anonyme |

External et les visiteurs anonymes n’appartiennent à aucun groupe RBAC ; tout ce qu’ils peuvent faire vient des autorisations accordées côté ressource : les groupes où ils ont été invités, les espaces de travail auxquels l’accès leur a été accordé, le contenu public.

Les comptes sont gérés par le panneau de configuration : seuls Admin et le propriétaire peuvent créer des utilisateurs ; en fonctionnement, on ne peut créer directement que des comptes User et Limited, un Admin s’obtenant en changeant le type d’un compte existant. Les noms d’utilisateur ne peuvent pas être modifiés et ne sont jamais réutilisés. La suppression est logique : l’état du compte passe à `Deleted`. Les comptes qui ne sont pas Active (suspendus, bannis, supprimés, en attente d’activation) ne sont placés dans aucun groupe RBAC par l’ordonnanceur et ne peuvent ni se connecter ni rafraîchir leurs jetons. Supprimer un compte ne supprime pas ses fichiers ni ses données d’application sur disque, et ne prévient pas les applications.

## Autorisations des appareils

Chaque appareil a sa propre paire de clés et son propre document DID ; le document de l’appareil est signé par le propriétaire et stocké dans system-config sous `devices/<name>/doc`. Un appareil signe une assertion de connexion avec sa clé privée pour obtenir une session ; un appareil retiré de la Zone ne peut plus se connecter ni rafraîchir.

- Les OOD rejoignent le groupe `ood` et ont accès à toutes les ressources ; l’ordonnanceur écrit `system/rbac/policy` en tant qu’OOD. Les nœuds de service ordinaires rejoignent le groupe `node` et, par défaut, ne peuvent que lire les paquets d’outils d’extension publiés par le Repo.
- node-daemon peut aussi accéder au system-config local avec une assertion de démarrage signée par la clé privée de l’appareil ; une fois le démarrage terminé, il ne lui reste que la possibilité de lire et de mettre à jour le document et les informations de l’appareil local. Voir [Noyau : system-config](kernel-system-config.md).
- Dans le service de fichiers, les sessions des appareils et des services système sont traitées comme des principaux de confiance, avec des autorisations d’administration sur tous les chemins.
- La possibilité pour un Agent d’exécuter des commandes sur un nœud est décidée par un administrateur, qui ouvre le nœud aux Agents dans le Desktop, sous « Paramètres > Environnements des agents > Nœuds », et choisit l’étendue de l’autorisation ; l’ordonnanceur génère alors des règles qui précisent exactement « quel Agent, quel nœud, quel type d’opération ».

> **Prévu :** faire aussi des appareils clients (téléphones, ordinateurs portables) et des capteurs des principaux d’autorisation, comme troisième dimension du contrôle en plus des utilisateurs et des applications : les autorisations d’un appareil client ne dépassent jamais celles de son propriétaire, et un capteur ne peut que signaler ses propres événements. Actuellement, ils n’ont pas de rôle dans le RBAC.

## Les données accessibles aux applications et aux Agents

### Applications

- La dimension application du RBAC cantonne une application à son propre périmètre : elle ne peut lire et écrire que les paramètres et l’état sous `users/<n’importe quel utilisateur>/apps/<elle-même>/`, ne peut lire que sa propre spécification, et ne peut accéder qu’aux buckets sous `obj://bucket/user/<elle-même>/`. Par intersection avec la dimension utilisateur, quand l’application X travaille pour l’utilisateur U, elle ne peut toucher que la partie des données de U qui appartient à X.
- Une application dans un conteneur ne peut écrire que dans son propre répertoire de données : `/opt/buckyos/data/home/<owner_user_id>/.local/share/<app_id>/` dans le conteneur, qui correspond à `$BUCKYOS_ROOT/data/home/<owner_user_id>/.local/share/<app_id>/` sur l’hôte. Les montages supplémentaires que l’application déclare dans son manifeste doivent se trouver dans `$BUCKYOS_ROOT` et sont en lecture seule par défaut ; ils ne sont accessibles en écriture que si `rw` est indiqué explicitement.
- Quand le backend d’une application appelle un service système pour le compte d’un utilisateur, il doit transmettre le jeton de session de l’utilisateur plutôt qu’utiliser sa propre identité de service. C’est une convention que le système n’impose pas ; s’y tromper conduit à des élévations de privilèges ou à des refus injustifiés.
- Le service de fichiers traite les applications de deux façons. Quand une application accède aux fichiers avec sa propre identité de service, les ACL par chemin ne lui donnent aucune autorisation, et seules les méthodes de partage (`share.*`) l’acceptent agissant pour un utilisateur. Quand l’interface web de l’application accède aux fichiers avec la session de l’utilisateur dans cette application, le contrôle se fait selon les ACL par chemin de l’utilisateur lui-même, sans restriction supplémentaire par la dimension application.
- Une application déclare les autorisations dont elle a besoin dans son `AppDoc` (`src/kernel/buckyos-api/src/permission.rs`) ; un administrateur les approuve à l’installation, et l’approbation est écrite dans la spécification de l’application. Les déclarations réellement contrôlées aujourd’hui sont : `user/home` (si le conteneur de l’Agent peut monter le home du propriétaire), `msg-center/notify` (envoyer des notifications système à l’utilisateur), et `sso/share/directed` et `sso/share/open` (si l’application peut partager des ressources avec des personnes d’autres Zones).

> **Prévu :** les autres éléments d’autorisation définis dans `permission.rs`, comme l’accès à l’Internet public (`wan`), l’accès au réseau local (`lan`), l’accès aux appareils IoT et la localisation, ne sont pour l’instant que des déclarations, sans restriction correspondante.

### Agent

Un Agent a son propre DID et ses propres clés ; il est porté par une instance d’application de runtime (l’AgentSpec lie l’Agent à cette instance). Le mode d’autorisation est choisi à la création de l’Agent et stocké dans `AgentSpec.permission_mode` ; l’Agent ne peut pas le modifier lui-même :

| | Mode lecture-écriture (par défaut) | Mode lecture seule |
| --- | --- | --- |
| Rôles dans la dimension application | `agent_read_write`, `agent_runtime`, `agent` | `agent_read_only` |
| Ce qu’il peut faire | La même chose que le propriétaire, à l’exception de quelques types d’enregistrements réservés au propriétaire (enregistrements des opérations du propriétaire, liaisons de ressources, écriture des alias d’objets) | Seulement `read`, `list`, `query`, `subscribe` |
| Identifiants bruts | Peut lire tout ce que le propriétaire peut lire | Lecture refusée de `users/<user>/settings` (qui contient l’empreinte du mot de passe), des clés privées d’Agent et de `security/*` |
| Le home du propriétaire dans le conteneur | Monté en lecture-écriture | Monté en lecture seule |
| Son propre AgentRoot | Lecture-écriture | Lecture-écriture |

Le runtime d’un Agent appelle les services système pour le compte du propriétaire ; la dimension utilisateur du RBAC est donc le propriétaire lui-même, et aucun des deux modes ne peut dépasser les autorisations du propriétaire. Le mode lecture seule conserve néanmoins les écritures nécessaires au fonctionnement de l’Agent : le signalement de son propre état, l’envoi et la réception dans sa propre boîte aux lettres, et les sessions, tâches et mémoire de son AgentRoot (`data/home/<owner>/agents/<agent_id>/`).

Par ailleurs, le propriétaire peut lire tous les objets de ses propres Agents (`obj://<agent-host>/*`), ce que les autres utilisateurs ne peuvent pas faire par défaut ; dans MessageHub, un Agent a sa propre boîte aux lettres et peut observer en lecture seule les conversations et les contacts du propriétaire. Un Agent peut aussi s’exécuter sur l’hôte (Host runtime, activé par l’administrateur du nœud) ; il est alors soumis aux autorisations sur les fichiers du processus hôte, sans l’isolation par montages en lecture seule d’un conteneur.

## Confidentialité

Le point de départ de BuckyOS est que les utilisateurs possèdent eux-mêmes les appareils qui stockent leurs données. La limite de confidentialité a donc deux niveaux : les données quittent-elles la Zone de l’utilisateur ; et, à l’intérieur de la Zone, qui peut lire les données de qui.

### Où sont les données

Les comptes, les profils, les documents DID, les spécifications des applications et des Agents, la politique RBAC et les clés des services se trouvent dans system-config sur l’OOD ; pour les mots de passe, seule l’empreinte calculée par le client est stockée, et la clé privée du propriétaire n’est pas dans la Zone. Le reste des données se trouve sous `$BUCKYOS_ROOT` : les fichiers personnels dans `data/home/<user>/` (servis par nfs-server), le répertoire public dans `data/srv/publish/`, les données d’application dans `data/home/<owner>/.local/share/<app_id>/`, les sessions, la mémoire et les espaces de travail des Agents dans `data/home/<owner>/agents/<agent_id>/`, et les familles de sessions de connexion dans `data/var/verify-hub/sessions.db`. Les buckets sont dans NamedStore (le stockage qui conserve les objets nommés par identifiant d’objet) ; les messages, les espaces de travail IA et le contenu de HomeStation sont dans le stockage propre à chaque service.

Tout cela se trouve sur les appareils de la Zone. Le système n’ajoute pas de chiffrement aux données sur disque ; la confidentialité repose sur le contrôle physique des appareils et sur le contrôle d’accès décrit ci-dessus. La liste complète des répertoires se trouve dans [Chemins et ports](../../sdk/fr/enterprise/paths-and-ports.md).

### Qui peut lire quoi dans la Zone

- L’utilisateur lui-même : sa configuration, ses fichiers, ses messages, ses espaces de travail, ses données d’application.
- Le propriétaire de la Zone : il a des autorisations d’administration sur tous les chemins du service de fichiers, y compris les home des autres utilisateurs ; après sudo, il est `su_admin` et peut accéder à toutes les ressources. Dans une Zone à plusieurs utilisateurs, le propriétaire est la partie de confiance.
- Les administrateurs : ils peuvent gérer les comptes, lister et lire tous les buckets, mais leur compte quotidien ne peut pas lire la configuration ni les fichiers des autres ; après sudo, ils sont au même niveau que le propriétaire.
- Les autres utilisateurs : ils ne voient que ce qui leur a été explicitement partagé. L’ACL par chemin d’un fichier peut accorder l’accès à un utilisateur donné (`user:<id>`), à tous les utilisateurs connectés (`zone_users`) ou à n’importe qui (`public`, en lecture seule) ; les autorisations se transmettent vers le bas de l’arborescence et peuvent être interrompues à n’importe quel niveau. Les chemins invisibles et les chemins inexistants renvoient le même résultat, ce qui empêche de s’en servir pour deviner des noms de fichiers.
- Les services système : ils détiennent les autorisations `kernel` et peuvent techniquement accéder à toutes les données.

### Ce qui sort de la Zone

Par défaut, les données des utilisateurs restent dans la Zone. Les voies suivantes font sortir des données de la Zone ou les rendent visibles à des personnes extérieures ; à l’exception des documents DID, toutes exigent une action du propriétaire ou de l’utilisateur :

- Les documents DID : les documents DID du propriétaire, de la Zone et des appareils sont publics ; ils contiennent les clés publiques et les informations nécessaires pour joindre la Zone (voir [Couche protocolaire : l’Internet libre](protocol-open-internet.md)).
- Le répertoire public : `public.<zone>` sert anonymement les fichiers sous `srv/publish`, et l’ACL de ce répertoire ne peut pas être restreinte.
- Les liens de partage : partager un fichier ou un dossier dans Fichiers donne un lien de la forme `share.<zone>/s/<token>`. Ce qui est partagé est un instantané pris à la création ; les modifications ultérieures du fichier d’origine n’affectent pas le lien. Un lien peut avoir un mot de passe, une date d’expiration et une option autorisant ou non le téléchargement, et peut être arrêté à tout moment ; les mots de passe erronés sont limités en fréquence ; les enregistrements d’accès sont conservés 90 jours. Le serveur ne stocke que les empreintes du jeton et du mot de passe.
- Les objets publics : les services système peuvent enregistrer des objets comme publics, que n’importe qui peut alors lire par identifiant d’objet via `/ndn/` ; des objets précis peuvent aussi être lus avec un jeton de capacité `bkt_` (voir [Protocole CYFS : le nouveau Content Network](cyfs-protocol.md)).
- Le contenu publié dans HomeStation : livré aux autres Zones selon son public (public, abonnés, amis, groupes de contacts, DID désignés) (voir [Couche protocolaire : (Agent) Content Network](protocol-content-network.md)).
- Les invitations : les espaces de travail IA et les groupes peuvent envoyer des invitations ciblées (à un DID précis) ou ouvertes, avec éventuellement une durée de validité et un nombre maximal de personnes ; les espaces de travail peuvent aussi autoriser des visiteurs anonymes. La session d’un invité n’est valable que pour cette ressource. Un DID d’une autre Zone figurant directement dans un groupe de l’espace de travail n’a pas besoin d’invitation préalable. Quand le membre se connecte avec ce DID sur la page de l’espace, celui-ci émet une invitation ciblée au nom du propriétaire et l’accepte. La session ne vaut que pour cet espace et prend fin lorsque le membre quitte le groupe.
- Les applications qui autorisent l’accès anonyme : une fois que l’installateur a autorisé `guest`, n’importe qui peut ouvrir l’application.
- La communication entre Zones : les messages envoyés à d’autres Zones, la synchronisation des groupes, et le DID, le nom affiché et l’avatar transmis lors d’une connexion inter-Zones.
- Les appels d’IA : avec des modèles dans le cloud, les invites et les pièces jointes sont envoyées au fournisseur configuré (la partie qui fournit les appels de modèles) ; avec uniquement des modèles locaux, rien ne sort de la Zone. Les enregistrements d’utilisation d’AICC (le point d’entrée unifié de la Zone pour les appels d’IA) ne conservent que qui, par quelle application, a appelé quel modèle et avec combien de tokens, pas le contenu.
- Le SN (nœud d’assistance sur l’Internet public) : quand la Zone n’a pas d’adresse publique, le SN fournit le DDNS et le relais du trafic, et peut voir l’adresse de la Zone et les métadonnées du trafic.

## Implémentation

- `src/kernel/verify_hub/` : verify-hub. `main.rs` contient les méthodes de connexion, sudo, le rafraîchissement et la révocation ; `family_store.rs` la persistance des familles de sessions ; `federation.rs` le code de la connexion fédérée par DID ; `directory.rs` la lecture des comptes et de la disponibilité des applications
- `src/kernel/buckyos-api/src/verify_hub_client.rs` : client verify-hub, constantes de durée de validité des jetons, génération des assertions de connexion
- `src/kernel/buckyos-api/src/app_availability.rs` : déclarations du jeton, politique et décision de disponibilité des applications
- `src/kernel/buckyos-api/src/app_identity.rs` : `AuthTarget` (cibles application et cibles système)
- `src/kernel/buckyos-api/src/hybrid_sso.rs` : méthodes de connexion, limites des sessions restreintes, paramètres SSO de la Zone
- `src/kernel/buckyos-api/src/cross_zone_auth.rs` : assertions de connexion inter-Zones, règles permettant à un appareil d’agir pour un principal, liste blanche des cibles
- `src/kernel/buckyos-api/src/rbac_config.rs` : modèle RBAC, politique par défaut intégrée, chargement de la politique
- `src/kernel/buckyos-api/src/runtime.rs` : vérification des signatures côté service, filtre des sessions restreintes, `enforce`, rafraîchissement des clés publiques de confiance
- `src/kernel/buckyos-api/src/system_config.rs` : le cache de 10 secondes du client system-config
- `src/kernel/buckyos-api/src/msg_queue.rs`, `src/kernel/kevent/src/http.rs` : les points d’entrée de kmsg et de kevent (sans authentification de l’appelant)
- `src/kernel/buckyos-api/src/object_url.rs` : normalisation des clés de ressources
- `src/kernel/buckyos-api/src/permission.rs` : déclarations d’autorisations des applications
- `src/kernel/buckyos-api/src/agent_permissions.rs` : contrôle des sessions du runtime d’Agent et modes d’autorisation
- `src/kernel/buckyos-api/src/resource_share.rs` : partage de ressources inter-Zones par les applications
- `src/kernel/buckyos-api/src/control_panel.rs` : `UserSettings`, `UserType`, `UserState`
- `src/kernel/buckyos-api/src/nfs_copy.rs` : contrôle des jetons dans le service de fichiers
- `src/rbac/` du dépôt buckyos-base : l’évaluateur RBAC et le contrôle à deux principaux
- `src/kRPC/src/session_token.rs` du dépôt buckyos-base : `RPCSessionToken` et le nommage des principaux sudo
- `src/kernel/sys_config_service/src/main.rs` : vérification des signatures par system-config, assertions de démarrage, filtre des sessions restreintes, protection en écriture des profils
- `src/kernel/scheduler/src/system_config_agent.rs` : `update_rbac` génère la politique dynamique ; seuls les comptes Active sont placés dans des rôles ; modes d’accès des applications pour la passerelle
- `src/kernel/scheduler/src/executor_auth.rs` : règles d’autorisation des exécuteurs de commandes des nœuds
- `src/kernel/node_daemon/src/app_loader.rs` : montages des conteneurs des applications et des Agents
- `src/rootfs/etc/boot_gateway.yaml` : `check_oauth` de la passerelle, en-têtes protégés, `public.<zone>`, routage des services
- `src/frame/control_panel/src/user_mgr.rs` : création et suppression d’utilisateurs, changement de type et vérification des droits de modification des mots de passe (`password_change_allowed`). Seul le propriétaire peut modifier le mot de passe de son compte propriétaire.
- `src/frame/control_panel/src/app_servcie_mgr.rs`, `src/frame/control_panel/src/app_installer.rs` : modification et réinitialisation des politiques de disponibilité des applications
- `src/frame/control_panel/src/app_install_frontdoor.rs` : l’installation d’applications exige un administrateur
- `src/frame/control_panel/src/sso_entry.rs`, `sso_settings.rs`, `oauth.rs`, `federation.rs`, `exclusive_invite.rs`, `app_login.rs`, `resource_share.rs` : inscription libre, paramètres SSO, OAuth externe, fédération par DID, invitations exclusives, connexion par l’application, partage de ressources
- `src/frame/control_panel/src/agent_mgr.rs` : mode d’autorisation à la création d’un Agent
- `src/frame/nfs_server/src/acl.rs`, `auth.rs`, `access.rs` : ACL par chemin des fichiers et identification des principaux
- `src/frame/nfs_server/src/share/` : liens de partage et répertoire public
- `src/frame/homestation/src/audience.rs` : publics de HomeStation
- `src/account.ts` du dépôt buckyos-websdk : l’empreinte du mot de passe côté navigateur

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [Identité et autorisations (verify-hub / session-token / RBAC)](../../design/arch/07_identity_and_rbac.md)
- [Cycle de vie des utilisateurs et modèle d’autorisations](../../design/arch/10_user_lifecycle_and_permissions.md)
- [Conception d’ensemble des mécanismes de sécurité de BuckyOS](<../../design/arch/BuckyOS Security Arch.md>)
- [Conception et configuration du RBAC](<../../design/arch/verify-hub/BuckyOS RBAC权限设计.md>)
- [Conception des mécanismes Login / AuthN / AuthZ](../../design/arch/verify-hub/Login机制设计.md)
- [Réflexions sur les autorisations des appareils dans BuckyOS](<../../design/arch/verify-hub/BuckyOS 设备权限.md>)
- [PRD du SSO hybride](<../../design/arch/verify-hub/BuckyOS 混合SSO PRD.md>)
- [Contrat technique du SSO hybride](../../design/arch/verify-hub/混合SSO技术契约.md)
- [Contrat des assertions de connexion inter-Zones](../../design/arch/verify-hub/跨Zone登录断言契约.md)
- [Inventaire des différentes connexions du système](../../design/arch/verify-hub/各种login整理.md)
