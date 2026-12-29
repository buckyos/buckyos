<!-- source: sdk/zh_CN/app-notify.md blob: 47098b89a3f6a45da2cebcb64d7661c88c2f4873 -->
# Envoyer des notifications à l’utilisateur

Quand une application a quelque chose à dire à l’utilisateur, ou a besoin qu’il prenne une décision, elle peut lui envoyer une notification système par le centre de messages msg-center. Cet article s’adresse aux développeurs d’applications. Il explique ce qu’est une notification, en quoi elle diffère d’un message ordinaire, les paramètres de `notify.send`, où l’utilisateur voit les notifications, l’autorisation que l’application doit déclarer pour en envoyer, et comment s’en servir en TypeScript et en Rust. Après l’avoir lu, vous devriez pouvoir faire envoyer des notifications par votre application à ses utilisateurs, poser des questions à l’utilisateur et obtenir ses réponses. Pour savoir comment une application se connecte et obtient un client msg-center, voir [BuckyOS Runtime](runtime.md).

## Qu’est-ce qu’une notification

Une notification est une affaire que msg-center remet à un utilisateur de la Zone. Il en existe deux sortes :

| `kind` | Usage | Où consulter son état |
| --- | --- | --- |
| `notice` | Informer l’utilisateur ; aucune réponse n’est attendue | L’enregistrement de cette notification dans msg-center : lue, ignorée |
| `input` | Poser une question à l’utilisateur et attendre sa réponse | Une tâche humaine que le système crée pour elle (une tâche du service de gestion des tâches TaskMgr attribuée à l’utilisateur) ; la réponse est le résultat de la tâche |

Chaque notification a un identifiant (commençant par `nt-`) et un état. L’expéditeur peut à tout moment lire l’état, attendre la réponse ou annuler la notification.

### Différence avec les messages

Les messages ordinaires de MessageHub (l’interface du centre de messages) sont des conversations entre personnes, Agents et groupes ; ils ont un contexte, et l’utilisateur peut y répondre. Les notifications sont différentes :

- Les notifications d’une application n’entrent dans aucune conversation. Elles apparaissent dans « Notifications système », où l’on ne peut pas écrire : l’utilisateur peut seulement confirmer, ignorer ou répondre sur la carte de la notification.
- Une notification a un état bien défini : l’expéditeur peut savoir si l’utilisateur l’a traitée et ce qu’il a répondu.
- Quand une même affaire est envoyée avec la même clé d’idempotence (`idempotency_key`), l’utilisateur n’est pas dérangé deux fois.
- L’utilisateur peut désactiver les notifications application par application.

Les notifications conviennent donc aux « choses que l’utilisateur doit savoir ou décider » : une sauvegarde est terminée, une synchronisation a rencontré un conflit et l’utilisateur doit choisir, une tâche demande la confirmation de l’utilisateur. Pour permettre à l’utilisateur de discuter d’une question avec un Agent, utilisez [Intégrer une conversation avec un Agent dans votre application](app-conversation-embed.md).

## Où l’utilisateur les voit

- « Notifications système » dans MessageHub. Elles sont réparties en trois sessions selon leur source : « Tâches » (`todo`, ce que les services système confient à l’utilisateur), « Agent » (`agent`, envoyées par des Agents) et « Notifications d’application » (`app`). Toutes les notifications envoyées par des applications tierces sont dans « Notifications d’application ». Chaque notification est une carte qui affiche l’AppId de l’application, `source.operation`, le titre et le corps ; `source.link` s’affiche comme un lien « Ouvrir la page associée » ; voir [Comment écrire `source.link`](#comment-écrire-sourcelink) ci-dessous. Une carte `notice` peut être ignorée ; sur une carte `input`, l’utilisateur peut choisir ou saisir directement une réponse.
- Chaque notification a un lien `https://<domaine de la Zone>/messagehub?notify=<ID de la notification>`, qui est l’`url` du résultat renvoyé ; l’ouvrir mène à cette carte. L’application peut le placer dans ses propres pages.
- Dans la disposition pour téléphone, une cloche se trouve en haut de l’écran d’accueil. Son compteur inclut les notifications pas encore traitées (`open`), et un appui affiche la liste.
- « Paramètres → Notifications » liste les applications qui ont déclaré envoyer des notifications, et l’utilisateur peut les désactiver une par une.

L’endroit exact où une notification est remise, et le fait qu’elle compte ou non comme non lue, sont décidés par le système et peuvent changer d’une version à l’autre ; les applications ne doivent pas en dépendre. Aujourd’hui, une notification envoyée par une application ne place qu’un enregistrement dans « Notifications d’application » : avec un `level` `quiet`, cet enregistrement est déjà lu ; avec les autres niveaux, il est non lu.

## Envoyer : `notify.send`

msg-center est un service kRPC monté sur `/kapi/msg-center`. Le SDK l’encapsule déjà. La requête se présente ainsi :

```json
{
  "to_user": "alice",
  "kind": "input",
  "level": "normal",
  "prompt": { "title": "Remplacer l’ancienne version ?", "message": "Un fichier du même nom existe déjà dans le dossier cible.", "controls": [] },
  "source": { "operation": "Synchroniser le dossier Photos", "link": "/app/sync.example.bns.did/conflicts/42" },
  "expires_at_ms": 1796383000000,
  "idempotency_key": "sync:conflict:42"
}
```

| Champ | Obligatoire | Description |
| --- | --- | --- |
| `to_user` | Oui | L’identifiant d’utilisateur de Zone de l’utilisateur cible. Une application ne peut notifier que son propre utilisateur : pour un service d’application, le propriétaire de l’instance ; dans une page web, l’utilisateur connecté |
| `kind` | Oui | `notice` ou `input` |
| `level` | Non | `quiet`, `normal`, `timely`, `urgent` ; `normal` par défaut. Indique avec quelle insistance vous souhaitez atteindre l’utilisateur ; la manière de le faire revient au système |
| `prompt` | Oui | Titre, corps et contrôles ; voir ci-dessous. Un titre est obligatoire ; sans `title`, `message` sert de titre, et ce qui dépasse 200 caractères est coupé |
| `source` | Non | D’où vient cette notification. Les applications utilisent en général `operation` (une phrase qui dit à quoi elle sert) et `link` (la page de l’application liée à cette affaire ; voir [Comment écrire `source.link`](#comment-écrire-sourcelink) ci-dessous). `source.app_id` est rempli par msg-center d’après l’identité de l’appelant ; toute valeur fournie par l’application est remplacée |
| `category` | Non | À ne pas remplir. msg-center la déduit de l’appelant ; les notifications d’une application sont toujours `app`, et toute autre valeur est refusée |
| `expires_at_ms` | Non | Échéance (millisecondes Unix). Une fois passée, une `notice` est archivée, la tâche d’un `input` est annulée, et l’état devient `expired`. msg-center vérifie toutes les 30 secondes. Sans échéance, la notification n’expire jamais |
| `idempotency_key` | Oui | Clé d’idempotence. Quand le même appelant envoie de nouveau avec la même clé, il récupère la notification créée la première fois, même si le contenu diffère, et rien n’est remis deux fois. Si l’envoi échoue en cours de route, renvoyer avec la même clé reprend là où il s’était arrêté |

Le format de `prompt` est le même que celui de la question d’une tâche humaine (`HumanTaskPrompt`) :

- `notice` n’a pas besoin de contrôles : laissez `controls` vide. Si vous le remplissez, il est vidé.
- La convention pour `input` : s’il y a des options, placez un contrôle à choix unique dont l’`id` est `option` ; si l’utilisateur doit écrire du texte, placez une zone de texte dont l’`id` est `text`. `inputPrompt()` du SDK (`input_prompt()` en Rust) génère les questions selon cette convention. Un `input` dont `controls` est vide reçoit une zone de texte.

La valeur renvoyée est la vue de la notification, `NotifyView`. Ses champs les plus utilisés :

```json
{
  "notify_id": "nt-9fe8e5c1da654fa59f8180f37d6df953",
  "url": "https://test.buckyos.io/messagehub?notify=nt-9fe8e5c1da654fa59f8180f37d6df953",
  "to_user": "alice",
  "kind": "input", "category": "app", "level": "normal",
  "status": "answered",
  "source": { "app_id": "notes.alice.bns.did" },
  "task_id": "t-…",
  "result": { "action": "answer", "values": { "option": "yes" }, "submitted_by": "alice", "committed_by": "alice|system:control-panel" }
}
```

États :

| État | `notice` | `input` |
| --- | --- | --- |
| `open` | Pas encore traitée | En attente de réponse |
| `read` | L’utilisateur l’a lue, ou elle a été confirmée (`ack`) | N’apparaît pas |
| `answered` | N’apparaît pas | Répondue (`result.action` vaut `answer`) |
| `dismissed` | Ignorée | L’utilisateur a choisi de l’ignorer (`result.action` vaut `dismiss`) |
| `expired` | Expirée | Expirée ; la tâche a été annulée |
| `canceled` | Annulée par l’expéditeur | La tâche a été annulée pour une autre raison, indiquée dans `closed_reason` |

`open` et `read` signifient que la notification n’est pas terminée ; les quatre autres sont des états finaux.

### Comment écrire `source.link`

`source.link` est la page où va l’utilisateur avec « Ouvrir la page associée ». Il y a deux façons de l’écrire :

| Page | Comment l’écrire | Exemple |
| --- | --- | --- |
| Une page de cette application que l’utilisateur doit voir sous sa propre identité | L’adresse de l’application dans le Desktop : `/app/<AppId>`, suivie du chemin, des paramètres de requête et du fragment `#` sur le site de l’application | `/app/sync.example.bns.did/conflicts/42` ; la page d’accueil du site avec des paramètres, `/?daily=42`, s’écrit `/app/sync.example.bns.did?daily=42` |
| Une page publique, ou un autre site web | Une adresse complète en `http://` ou `https://` | `https://example.com/help` |

Quand l’utilisateur ouvre un lien du premier type, le système le traite comme le bureau ouvre une application : il utilise d’abord la session du bureau pour établir une session pour l’application, puis va à cette page, en gardant tels quels le chemin, les paramètres de requête et le fragment. Sur un ordinateur, l’application s’ouvre dans une fenêtre du bureau ; dans un navigateur de téléphone, elle s’ouvre dans un nouvel onglet ou dans le bureau, selon ce que l’application déclare. Quand l’utilisateur n’a pas accès ou que l’application ne tourne pas, l’utilisateur voit l’explication du système, pas la page de connexion de l’application. Cette forme ne contient pas le domaine de la Zone : un service d’application peut donc aussi l’utiliser quand il envoie des notifications en arrière-plan.

L’adresse complète du site de l’application (`https://<nom d’hôte de l’application>.<domaine de la Zone>/…`, soit `${location.origin}/…` dans la page web de l’application) peut aussi être utilisée : MessageHub reconnaît les sites des applications installées et établit aussi la session d’abord. La différence se voit hors de MessageHub : quand cette adresse est copiée ailleurs et ouverte directement, l’application demande à l’utilisateur de se reconnecter si le navigateur n’a pas de session pour l’application ; `/app/<AppId>…` établit la session d’abord, où qu’elle soit ouverte. BuckyOS 0.7.1 et les versions antérieures ouvrent l’adresse complète du site d’une application comme un lien ordinaire, sans établir de session.

En outre :

- Ne mettez pas de session, de jeton ni de code d’autorisation dans le lien. Le système établit la session à l’ouverture de la page ; les autres applications du même utilisateur peuvent aussi lire la notification.
- Le lien ne doit contenir ni barre oblique inverse ni caractère de contrôle, et ne doit pas commencer par `//` ; la partie qui suit `/app/<AppId>` fait au plus 4096 caractères. Les protocoles autres que `http` et `https` ne sont pas affichés comme un lien.

## Lire, attendre et annuler

| Méthode | Effet |
| --- | --- |
| `notify.get {notify_id}` | Lit l’état actuel d’une notification |
| `notify.list {…}` | Liste les notifications de l’utilisateur, des plus récentes aux plus anciennes. Les filtres facultatifs sont `status` (un tableau), `kind`, `category`, `app_id`, `agent_did`, `session_id`, `goal_id`, `since_ms` ; la pagination utilise `limit` (50 par défaut, 200 au plus) et le `next_cursor` renvoyé |
| `notify.cancel {notify_id, reason?}` | Annule une notification que vous avez envoyée. La tâche d’un `input` se termine par une annulation ; une notification déjà terminée reste en l’état |
| `notify.ack {notify_id}` | Marque une `notice` comme lue |
| `notify.dismiss {notify_id}` | Ignore une `notice` |

Un `input` ne peut pas recevoir `ack` ni `dismiss`. Sa réponse est le résultat de tâche soumis à TaskMgr, et la première soumission l’emporte. Quand l’utilisateur répond sur la carte, c’est ainsi que la réponse est soumise.

Attendre une réponse demande une échéance : `waitNotify()` du SDK (`runtime.wait_notify()` en Rust) lit l’état une fois, puis interroge toutes les 0,5 seconde, en doublant l’intervalle à chaque fois jusqu’à 30 secondes, et renvoie la dernière vue quand la notification se termine ou que l’échéance est passée. Si vous lui donnez un client kevent (notification d’événements du noyau), il se réveille plus tôt dès que la tâche change.

Les trois autres méthodes, `notify.summary` (compteurs de badge), `notify.list_apps` et `notify.set_app` (interrupteurs par application), sont réservées aux pages du système ; une application qui les appelle reçoit `NoPermission`.

## L’autorisation de notification de l’application

### Déclaration

Pour envoyer des notifications, une application doit déclarer l’entrée suivante dans `permissions` de `app.json` :

```json
{ "scope_path": "msg-center/notify", "required": false, "actions": ["write"], "exp": null }
```

Le serveur ne regarde que `scope_path` et `exp` (la date d’expiration ; `null` signifie toujours valable). Pour le reste de `app.json`, voir [Applications web statiques](app-static-web.md).

- À l’installation, cette entrée est approuvée par défaut, même si `required` vaut `false`. Lors d’une installation depuis le bureau, l’utilisateur voit « Vous envoyer des notifications » dans la liste des autorisations et peut la décocher.
- Lors de la mise à niveau vers la première version qui la déclare, elle est aussi approuvée par défaut, sans nouvelle confirmation.
- Après l’installation, l’utilisateur l’active ou la désactive application par application dans « Paramètres → Notifications ». Tant que l’utilisateur n’a pas touché à l’interrupteur, c’est l’approbation donnée à l’installation qui s’applique. L’interrupteur est conservé dans msg-center, et l’application ne peut pas le modifier elle-même.

### Vérifications à l’envoi

Quand une application (un service d’application, ou une page d’application ouverte dans le navigateur) appelle `notify.send` :

| Situation | Résultat |
| --- | --- |
| Pas de déclaration, déclaration expirée, ou application qui n’existe plus | Code d’erreur `NOTIFY_NOT_DECLARED` |
| L’utilisateur a désactivé les notifications de cette application | Code d’erreur `NOTIFY_DISABLED` ; `data.app_instance_id` est l’identifiant de l’instance d’application |
| Notifier un autre utilisateur | `NoPermission` |

La lecture, la liste, l’annulation, `ack` et `dismiss` ne sont pas affectés par l’interrupteur. Quand vous recevez `NOTIFY_DISABLED`, ne réessayez pas : c’est le choix de l’utilisateur. Si nécessaire, indiquez à l’utilisateur, dans l’interface de votre application, que les notifications sont désactivées.

### L’application agit sur les notifications avec l’identité de l’utilisateur

Une application lit et traite les notifications avec l’identité de l’utilisateur auquel elle appartient :

- elle peut lire et lister toutes les notifications de cet utilisateur, pas seulement les siennes, mais aussi celles envoyées par d’autres applications et par des Agents ;
- elle peut confirmer ou ignorer n’importe quelle `notice` de cet utilisateur ;
- elle ne peut annuler que les notifications qu’elle a envoyées elle-même ;
- elle peut soumettre à TaskMgr la réponse d’un `input`.

C’est pourquoi `result.committed_by` est important : il enregistre qui a soumis la réponse, au format `<utilisateur>|<source>`. Quand l’utilisateur répond sur la carte dans MessageHub, il vaut `<utilisateur>|system:control-panel` ; quand l’application soumet elle-même, il vaut `<utilisateur>|app:<ID de l’instance d’application>`. Pour le modèle d’identité et d’autorisations du système, voir [Autorisations et confidentialité](../../doc/fr/permission-and-privacy.md).

## Utilisation

### TypeScript

Les pages d’application dans le navigateur, comme les applications de script écrites en Node.js ou en Deno, utilisent toutes le `MsgCenterClient` du SDK. Voici un exemple dans une page web :

```ts
import { buckyos, inputPrompt, waitNotify, NOTIFY_ERR_DISABLED } from 'buckyos'

await buckyos.initBuckyOS('sync.example.bns.did')
const account = await buckyos.getAccountInfo()
if (!account) throw new Error('not signed in')
const msgCenter = buckyos.getMsgCenterClient()

// Informer l’utilisateur
try {
  await msgCenter.notifySend({
    to_user: account.user_id,
    kind: 'notice',
    prompt: { title: 'Synchronisation terminée', message: 'Le dossier Photos est synchronisé.' },
    source: { operation: 'Synchroniser le dossier Photos', link: '/app/sync.example.bns.did/history' },
    idempotency_key: 'sync:done:2026-12-04',
  })
} catch (error) {
  if ((error as { code?: string }).code === NOTIFY_ERR_DISABLED) console.info('L’utilisateur a désactivé les notifications de cette application')
  else throw error
}

// Poser une question à l’utilisateur et attendre au plus 1 heure
const deadline = Date.now() + 3_600_000
const view = await msgCenter.notifySend({
  to_user: account.user_id,
  kind: 'input',
  prompt: inputPrompt('Remplacer l’ancienne version ?', 'Un fichier du même nom existe déjà dans le dossier cible.', [
    { value: 'yes', label: 'Remplacer' },
    { value: 'no', label: 'Conserver' },
  ]),
  expires_at_ms: deadline,
  idempotency_key: 'sync:conflict:42',
})
const done = await waitNotify(msgCenter, view.notify_id, deadline, { kevent: buckyos.getKEventClient() })
if (done.status === 'answered') {
  console.log('L’utilisateur a choisi', done.result?.values?.option)
} else {
  await msgCenter.notifyCancel(view.notify_id, 'no_longer_needed')
}
```

Les types portent les mêmes noms et les mêmes champs qu’en Rust (snake_case). Les méthodes de `MsgCenterClient` sont `notifySend`, `notifyGet`, `notifyList`, `notifyAck`, `notifyDismiss` et `notifyCancel`. Fonctions utilitaires courantes :

- `inputPrompt(title, message, options, allowText = false)` : construit une question `input` selon la convention ;
- `waitNotify(msgCenter, notifyId, deadlineMs, { kevent? })` : attend la fin de la notification ou l’échéance ;
- `isNotifyClosed(status)` : indique si un état est final ;
- `promptOptions(prompt)`, `validateNotifyAnswer(answer, prompt)`, `answerNotify(msgCenter, taskMgr, notifyId, answer)` : pour les pages système qui construisent leur propre interface de réponse ; les applications ordinaires n’en ont en général pas besoin ;
- les constantes `NOTIFY_ERR_NOT_DECLARED` et `NOTIFY_ERR_DISABLED`.

### Rust

Dans le processus d’un service d’application, une fois le Runtime initialisé et connecté (voir [BuckyOS Runtime](runtime.md)) :

```rust
use buckyos_api::*;

async fn ask_owner(owner: &str, now_ms: u64) -> std::result::Result<(), RPCErrors> {
    let runtime = get_buckyos_api_runtime()?;
    let msg_center = runtime.get_msg_center_client().await?;

    // Informer l’utilisateur
    let notice = NotifySendReq::notice(owner, "Synchronisation terminée", "Le dossier Photos est synchronisé.", "sync:done:2026-12-04");
    match msg_center.notify_send(notice).await {
        Err(e) if e.detail().is_some_and(|d| d.code == NOTIFY_ERR_DISABLED) => {
            println!("L’utilisateur a désactivé les notifications de cette application");
        }
        other => {
            other?;
        }
    }

    // Poser une question à l’utilisateur et attendre au plus 1 heure
    let deadline = now_ms + 3_600_000;
    let mut ask = NotifySendReq::input(
        owner,
        "Remplacer l’ancienne version ?",
        "Un fichier du même nom existe déjà dans le dossier cible.",
        vec![HumanPromptOption::new("yes", "Remplacer"), HumanPromptOption::new("no", "Conserver")],
        false,
        "sync:conflict:42",
    );
    ask.expires_at_ms = Some(deadline);
    let view = msg_center.notify_send(ask).await?;
    let view = runtime.wait_notify(&view.notify_id, deadline).await?;
    if view.status == NotifyStatus::Answered {
        let option = view.result.as_ref().and_then(|r| r.option());
        println!("L’utilisateur a choisi {:?}", option);
    } else {
        msg_center
            .notify_cancel(&view.notify_id, Some("no_longer_needed".to_string()))
            .await?;
    }
    Ok(())
}
```

Pour un service d’application, `owner` est le propriétaire de l’instance, c’est-à-dire la variable d’environnement `BUCKYOS_OWNER_USER_ID`. Rust dispose aussi de `input_prompt()`, `prompt_options()`, `NotifyAnswer` et `runtime.answer_notify()`, de même sens que les fonctions TypeScript du même nom.

## À éviter

- Ne prenez pas « envoyée » ou « lue » pour « répondue ». La réponse à un `input` ne se lit que dans `status` et `result`.
- N’écrivez pas de boucle d’attente sans échéance. Donnez toujours une échéance à `waitNotify` / `wait_notify`, de préférence la même que `expires_at_ms`.
- Ne gardez pas votre propre copie de l’état d’une notification ; interrogez-le avec `notify.get` quand vous en avez besoin.
- N’utilisez pas les notifications à la place des conversations. Les notifications d’une application n’apparaissent dans aucun historique de conversation.
- Ne changez pas de clé d’idempotence à chaque fois pour une même affaire : l’utilisateur recevrait de nombreuses notifications en double.
- Ne mettez pas dans les notifications un contenu que seule votre application devrait voir. Les autres applications du même utilisateur peuvent aussi lire ces notifications.
- Ne réessayez pas après avoir reçu `NOTIFY_DISABLED`.

## Implémentation

- `src/kernel/buckyos-api/src/msg_notify.rs` : requêtes, vues, états, codes d’erreur, `NotifySendReq::notice` / `input`, `input_prompt`
- `src/kernel/buckyos-api/src/msg_center_client.rs` : les méthodes du client Rust, comme `notify_send`
- `src/kernel/buckyos-api/src/runtime.rs` : `wait_notify`, `answer_notify`
- `src/kernel/buckyos-api/src/taskdata.rs` : `HumanTaskPrompt`, `HumanPromptOption`
- `src/kernel/buckyos-api/src/permission.rs` : `APP_PERMISSION_NOTIFY` (`msg-center/notify`)
- `src/kernel/buckyos-api/src/rbac_config.rs` : la politique d’autorisations de `obj://msg-center/notify`
- `src/frame/msg_center/src/notify.rs` : l’implémentation de `notify.*` : identité de l’appelant, envoi, remise, état, vérification de l’expiration
- `src/frame/msg_center/src/notify_apps.rs` : la vérification de la déclaration des applications et les interrupteurs de l’utilisateur
- `src/frame/control_panel/src/app_install_planner.rs` : l’approbation par défaut de l’autorisation de notification à l’installation et à la mise à niveau
- `src/frame/control_panel/src/app_installer.rs` : pas de nouvelle confirmation de l’autorisation de notification lors d’une mise à niveau
- `../buckyos-websdk/src/msg_center_client.ts` : les méthodes TypeScript comme `notifySend`, ainsi que `inputPrompt`, `waitNotify`, `answerNotify`
- `src/frame/desktop/src/app/messagehub/notify/` : les cartes de notification de MessageHub
- `src/frame/desktop/src/desktop/tray/TrayButtons.tsx` : la cloche de notifications de la disposition pour téléphone
- `src/frame/desktop/src/app/settings/pages/NotificationsPage.tsx` : « Paramètres → Notifications »

## Pour aller plus loin

Les documents suivants sont des documents de conception internes, en chinois. Ils peuvent être en retard sur l’implémentation ; le code fait foi.

- [System Notify : l’interface par laquelle une application notifie l’utilisateur](<../../design/message_hub/System Notify.md>)
- [Message Center](<../../design/message_hub/Message Center.md>)
