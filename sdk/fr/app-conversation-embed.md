<!-- source: sdk/zh_CN/app-conversation-embed.md blob: d5249681dab68033205959e1c50257a88340dac1 -->
# Intégrer une conversation avec un Agent dans votre application

Quand une application veut que l’utilisateur converse avec un Agent dans sa propre page, elle n’a pas besoin d’écrire une interface de discussion : elle peut intégrer dans une iframe la page de conversation système fournie par la Zone. Cet article s’adresse aux développeurs d’applications web. Il explique quand cette approche convient, le code minimal à écrire, comment choisir la session à ouvrir, comment joindre du contenu, comment le système détermine l’identité de l’application, ce que l’application peut obtenir et ce qu’elle ne peut pas obtenir, puis donne le tableau des messages du protocole et un exemple complet. Vous devez d’abord connaître les méthodes de connexion décrites dans [Applications web statiques](app-static-web.md) et [BuckyOS Runtime](runtime.md).

## Quand l’utiliser

Le scénario typique est « discuter de ce document avec un Agent » : l’utilisateur clique dans un éditeur, une conversation avec son propre Agent (un agent intelligent doté de son propre DID, exécuté par le système) apparaît à côté, l’application envoie le document courant en pièce jointe, puis l’utilisateur continue à discuter dans le cadre. L’éditeur de texte intégré, Text Editor, fonctionne ainsi.

Ce que vous intégrez est la page `/embed/conversation` fournie par Desktop (le bureau BuckyOS dans le navigateur). Elle affiche le même composant de conversation que celui utilisé par MessageHub (le centre de messages). Répondre aux questions de l’Agent, arrêter le tour en cours (un cycle de raisonnement dans une session), les pièces jointes, la voix, les émojis, l’affichage Markdown : tout cela vient avec le système. L’application n’a pas à l’implémenter, ni à suivre les mises à niveau du système.

Il y a une autre raison à ce choix : la page de conversation système utilise la propre session de connexion de l’utilisateur sous le domaine racine de la Zone, et le jeton ne passe jamais par l’application ; la page système ne transmet pas non plus le contenu des messages à l’application. L’application sait seulement si la session existe et ce que fait l’Agent.

Quand cela ne convient pas : l’application doit interagir avec l’Agent automatiquement en arrière-plan, ou doit lire le contenu de la conversation. Il n’existe actuellement aucune interface de ce type pour les applications ; voir « Ce que l’application peut obtenir » plus bas.

## Utilisation minimale

Le point d’entrée `buckyos/app-frame` du SDK fournit `ConversationEmbed`. Il ne gère qu’une iframe : il construit l’adresse de l’iframe, mène la poignée de main et relaie les messages.

```ts
import { buckyos } from 'buckyos'
import { ConversationEmbed } from 'buckyos/app-frame'

await buckyos.initBuckyOS('notes.example.bns.did')
const iframe = document.querySelector<HTMLIFrameElement>('#agent')!

const embed = new ConversationEmbed({
  systemOrigin: `${location.protocol}//${buckyos.getZoneHostName()}`,
  frame: () => iframe,
  init: { target: { kind: 'agent' }, theme: 'light', locale: navigator.language, placeholder: 'Posez une question sur cette note' },
  onState: (state) => console.log('state', state.status, state.sessionId, state.error),
  onTurn: (mode) => console.log('turn', mode),
  onError: (code) => console.log('error', code),
})
iframe.allow = 'clipboard-write'  // avant de définir src ; permet au bouton Copier de la page de conversation d’écrire dans le presse-papiers
iframe.src = embed.url

// Envoyer un message au nom de l’utilisateur ; les appels faits avant la fin de la poignée de main sont mis en file d’attente, puis envoyés dans l’ordre
embed.send({ text: 'Discutons de cette note', attachments: [{ kind: 'cyfs-path', path: 'cyfs:///home/alice/notes/plan.md' }] })

embed.update({ theme: 'dark' })   // suivre le thème et la langue de l’application
embed.dispose()                   // à appeler quand on retire l’iframe
```

- `systemOrigin` est le domaine racine de la Zone, par exemple `https://test.buckyos.io`. Le protocole doit être le même que celui de la page de l’application : construisez-le donc avec `location.protocol`. Appelez `getZoneHostName()` après `initBuckyOS()`.
- `init` est transmis à la page système lors de la poignée de main : `target` détermine la session à ouvrir (section suivante) ; `theme` vaut `light` ou `dark` ; `locale` est un code de langue, et la page système choisit une langue qu’elle prend en charge, l’anglais à défaut de correspondance ; `placeholder` est le texte d’indication du champ de saisie, 200 caractères au plus.
- `allow="clipboard-write"` délègue à la page système l’écriture dans le presse-papiers ; à définir avant `src`. La page système ne lit pas le presse-papiers : `clipboard-read` n’est pas nécessaire. Sans cette délégation, la page système copie le texte par l’ancienne interface du navigateur ; quand les deux sont refusées, elle demande à l’utilisateur de copier à la main.
- La page système occupe toute la hauteur de l’iframe. Sur téléphone, le champ de saisie reste au-dessus du clavier virtuel quand celui-ci s’ouvre.

## Quelle session ouvrir : `target`

Une session désigne ici une conversation entre l’utilisateur et un Agent dans MessageHub ; pour l’Agent, c’est une session d’interface.

| `target` | Session ouverte |
| --- | --- |
| `{ kind: 'agent', agentDid?, memoryMode? }` | La session la plus récente entre l’utilisateur et cet Agent créée par cette application. S’il n’y en a pas encore, une session vide est affichée, et le premier message (le `send` de l’application, ou un message envoyé par l’utilisateur depuis le champ de saisie) la crée |
| `{ kind: 'session', sessionId }` | La session indiquée, mais seulement si elle a été créée par cette application ; pour toute autre session, `denied` est renvoyé, et pour une session inexistante, `not_found` |

Sans `agentDid`, c’est l’Agent par défaut de l’utilisateur qui est utilisé : le premier des Agents de l’utilisateur qui est installé et utilisable. Si l’utilisateur n’a aucun Agent, `not_found` est renvoyé. Quand `agentDid` est indiqué, la page système vérifie seulement qu’il est au format DID, pas qu’il s’agit d’un Agent de cet utilisateur ; on l’omet donc en général.

`memoryMode` est le mode de mémoire de la session, qui détermine le rapport entre cette session et la mémoire à long terme de l’Agent :

| `memoryMode` | Signification |
| --- | --- |
| `normal` | Une session ordinaire : elle lit la mémoire à long terme, et ce qui s’y dit est aussi écrit dans la mémoire à long terme |
| `no_write` | Elle lit la mémoire à long terme, mais ce qui s’y dit, ainsi que le travail créé à partir d’elle, n’y est pas écrit |
| `no_read_write` | Elle ne lit ni n’écrit |

Quand `memoryMode` est indiqué, seules les sessions de ce mode comptent ; s’il n’y en a pas, une nouvelle est créée dans ce mode. Le mode d’une session existante n’est jamais modifié. Sans `memoryMode`, les sessions de n’importe quel mode créées par cette application comptent, et une nouvelle session est en `normal`.

Une fois la session créée, le `sessionId` reçu par `onState` est son identifiant. L’application peut le conserver pour rouvrir plus tard la même session avec `{ kind: 'session', sessionId }`. La forme `agent` ouvre toujours la plus récente : si vous voulez que chaque document ait sa propre conversation, enregistrez vous-même le `sessionId`.

Ces sessions sont des sessions ordinaires entre l’utilisateur et l’Agent. Elles sont conservées dans le propre centre de messages de l’utilisateur, qui peut aussi les voir dans MessageHub.

## Envoyer des messages et des pièces jointes

`send({ text, attachments })` envoie un message au nom de l’utilisateur. Le message apparaît dans la session, et l’utilisateur le voit.

- `text` fait au plus 65536 caractères et `attachments` au plus 32 éléments ; au-delà, la page système renvoie `invalid_params`. Un message dont `text` est vide et qui n’a pas de pièce jointe est ignoré.
- Tant que la page système n’a pas encore déterminé la session (la poignée de main vient de se terminer et le chargement est en cours), les messages sont mis en file d’attente puis envoyés dans l’ordre une fois la page prête. Si la cible est en erreur (par exemple `not_found`), les messages en attente ne sont pas envoyés.
- Si l’envoi échoue, l’application reçoit une erreur `denied`.

Les pièces jointes sont des références à du contenu de la Zone (`TransferableContentRef`). Les deux formes sont traitées différemment :

| Pièce jointe | Envoi |
| --- | --- |
| `{ kind: 'object-id', objectId }` | Envoyée comme pièce jointe du message ; elle référence un objet nommé (un objet immuable identifié par le hachage de son contenu) |
| `{ kind: 'cyfs-path', path }` | Un chemin ne désigne pas un objet précis : la page système l’ajoute comme une ligne de texte à la suite du corps du message, par exemple `cyfs:///home/alice/notes/plan.md`. L’Agent lit ce chemin avec ses propres autorisations |

Avec `cyfs-path`, c’est donc l’Agent, et non l’application, qui doit pouvoir lire le fichier : que l’application puisse lire ce fichier ne signifie pas que l’Agent le peut aussi.

## État, tours et erreurs

La page système informe l’application de ce qui se passe par trois fonctions de rappel :

- `onState` : `loading` (chargement en cours), `ready` (prête ; avec `sessionId` si la session existe), `error` (avec `error` ; valeurs ci-dessous).
- `onTurn` : ce que la session est en train de faire.
- `onError` : la cause d’une erreur.

Valeurs de `onTurn` :

| Valeur | Signification |
| --- | --- |
| `idle` | Inactive |
| `running` | L’Agent traite le premier message de la file |
| `interrupted` | L’Agent a redémarré en cours de traitement |
| `paused` | En pause |
| `answer` | L’Agent a posé une question et attend la réponse de l’utilisateur |

Codes d’erreur :

| Code d’erreur | Quand il apparaît |
| --- | --- |
| `invalid_params` | `target` est mal formé ; le contenu de `send` est mal formé ou dépasse les limites |
| `not_found` | L’utilisateur n’a pas d’Agent utilisable ; la session indiquée n’existe pas |
| `denied` | L’intégrateur n’est pas une page web d’une application de cette Zone ; la session n’a pas été créée par cette application ; l’envoi a échoué |

Par ailleurs, quand la page système échoue elle-même à charger des données, `onState` reçoit `error: 'unavailable'`, et il n’y a pas d’`onError` dans ce cas.

L’application peut se servir de ces informations pour adapter sa propre interface, par exemple désactiver temporairement le bouton « discuter » pendant que l’Agent répond.

## Règles

### Qui peut intégrer

La page de conversation système ne répond qu’aux intégrateurs situés dans la Zone : la page qui l’intègre doit utiliser le même protocole que la page système, et son domaine doit être celui de la Zone ou l’un de ses sous-domaines. Les autres pages n’obtiennent aucune réponse, pas même le début d’une poignée de main. Une page servie par un serveur de développement local (`localhost`) ne peut donc pas l’intégrer : installez l’application dans la Zone pour la déboguer.

En plus de cela, l’intégrateur doit être une page web d’une application. Chaque instance d’application a un nom d’hôte web, et l’adresse de sa page est `<nom d’hôte>.<domaine de la Zone>` (voir « Adresse d’accès » dans [Applications web statiques](app-static-web.md)). La page système cherche, dans la liste des applications disponibles pour l’utilisateur connecté, une application qui déclare ce nom d’hôte ; si elle n’en trouve pas, elle renvoie `denied`.

### Comment l’identité de l’application est déterminée

La page système déduit de quelle application il s’agit à partir de l’origine de l’intégrateur, et en retient l’AppId (par exemple `notes.example.bns.did`). Le protocole n’a aucun champ permettant à l’application de déclarer elle-même son identité, et rien de ce que l’application écrit dans l’URL ou dans les messages n’est pris pour son identité.

Quand le premier message (envoyé par l’application, ou saisi par l’utilisateur dans le cadre) crée la session, la page système enregistre cet AppId dans l’état d’interface de la session (clé `ui.source`). Les « sessions créées par cette application » sont ensuite déterminées d’après cette marque. Le jeton propre de l’application ne peut pas modifier l’état d’interface de la session (voir la section suivante) : l’application ne peut donc pas changer cette marque.

### Ce que les messages ne transportent pas

- Ni jeton ni cookie. La page système utilise la session de connexion de l’utilisateur sous le domaine racine de la Zone ; l’adresse de l’iframe ne contient qu’un nonce à usage unique et l’origine de la page de l’application : `<systemOrigin>/embed/conversation#bce=<nonce>&po=<origine de l’application>`.
- La page système ne renvoie pas le contenu des messages à l’application, seulement l’état de la session, son identifiant et l’état du tour.
- Les deux côtés vérifient la fenêtre source et l’origine de chaque message reçu, et la poignée de main vérifie en plus le nonce.

## Ce que l’application peut obtenir

L’application ne sait que trois choses : si la session existe (et son identifiant), ce que fait l’Agent, et quelle erreur s’est produite.

L’application ne peut pas non plus lire la session avec son propre jeton. Le jeton de connexion qu’obtient une page d’application dans le navigateur est, comme celui du service de l’application, lié à l’instance d’application. Quand le centre de messages msg-center reçoit un tel jeton, il vérifie les autorisations de l’application en plus de celles de l’utilisateur, et la politique d’autorisations que le système donne aux applications ne contient aucune règle de lecture ou d’écriture des sessions de l’utilisateur. Lister les sessions (`msg.list_sessions`), lire les messages d’une session (`msg.list_session`), lire ou écrire l’état d’interface d’une session (`ui_session.*`) : tout cela renvoie `NoPermission`. Pour la conception d’ensemble des utilisateurs et des autorisations, voir [Autorisations et confidentialité](../../doc/fr/permission-and-privacy.md).

Pour l’instant, une application n’a donc aucun moyen d’obtenir le contenu d’une conversation. En concevant votre application, considérez la conversation comme une affaire entre l’utilisateur et l’Agent : l’application amène l’utilisateur dans la conversation et joint les éléments, et l’utilisateur décide lui-même de ce qu’il fait du résultat.

## Limites connues

- L’utilisateur doit s’être connecté sous le domaine racine de la Zone. La page de l’application se connecte sous son propre domaine, ce qui est distinct de la connexion sous le domaine racine. Sans session de connexion sous le domaine racine, l’iframe affiche la page de connexion de la Zone, et l’application ne reçoit ni poignée de main ni état. Une fois que l’utilisateur s’est connecté dans le cadre, la page revient à la conversation et la poignée de main se fait normalement. L’application peut inviter l’utilisateur à se connecter dans le cadre si elle ne reçoit pas d’`onState` pendant un certain temps, ou masquer ou remplacer cette iframe.
- Une iframe correspond à une seule poignée de main. La page système n’accepte que le premier `embed.init` ; pour changer de `target`, créez une nouvelle iframe et un nouveau `ConversationEmbed`.
- Avec la forme `agent`, une application ne peut pas avoir en même temps deux sessions de même mode de mémoire ouvertes avec le même Agent : c’est toujours la plus récente qui s’ouvre.
- Quand l’utilisateur n’a pas d’Agent utilisable, l’application n’obtient que `not_found` ; elle doit inviter l’utilisateur à créer d’abord un Agent.

## Protocole (`buckyos.conversation-embed` v1)

Sans le SDK, vous pouvez implémenter directement le protocole. Chaque message est un objet envoyé avec `postMessage` :

```json
{ "protocol": "buckyos.conversation-embed", "version": 1, "type": "<type>", "payload": { } }
```

L’application fait pointer l’iframe vers `<systemOrigin>/embed/conversation#bce=<nonce>&po=<origine de l’application>`. Une fois l’intégrateur accepté, la page système envoie `embed.hello` toutes les 250 millisecondes jusqu’à recevoir `embed.init`.

| `type` | Sens | `payload` |
| --- | --- | --- |
| `embed.hello` | Page système → application | `{ nonce }`, égal au nonce de l’adresse |
| `embed.init` | Application → page système | `{ nonce, target, theme, locale, placeholder? }` |
| `embed.update` | Application → page système | `{ theme?, locale? }` |
| `embed.send` | Application → page système | `{ text, attachments? }` |
| `embed.state` | Page système → application | `{ status, sessionId?, error? }` |
| `embed.turn` | Page système → application | `{ mode }` |
| `embed.error` | Page système → application | `{ code }` |

Avant de recevoir `embed.init`, la page système ignore tout autre message de l’application.

## Exemple

Voici un panneau pour « discuter de la note courante avec l’Agent » : un clic sur le bouton crée l’iframe et envoie la note en pièce jointe ; le bouton est désactivé pendant que l’Agent répond.

```ts
import { buckyos } from 'buckyos'
import { ConversationEmbed, type ConversationEmbedTurnMode } from 'buckyos/app-frame'

// buckyos.initBuckyOS() a déjà été appelé au démarrage de la page, et l’utilisateur est connecté
let embed: ConversationEmbed | null = null

export function discuss(notePath: string, panel: HTMLElement, button: HTMLButtonElement) {
  if (!embed) {
    const iframe = document.createElement('iframe')
    iframe.style.cssText = 'width:100%;height:100%;border:0'
    iframe.allow = 'clipboard-write'
    panel.replaceChildren(iframe)
    embed = new ConversationEmbed({
      systemOrigin: `${location.protocol}//${buckyos.getZoneHostName()}`,
      frame: () => iframe,
      init: { target: { kind: 'agent', memoryMode: 'no_write' }, theme: 'light', locale: navigator.language, placeholder: 'Posez une question sur cette note' },
      onState: (state) => { panel.dataset.status = state.status },
      onTurn: (mode: ConversationEmbedTurnMode) => { button.disabled = mode === 'running' },
      onError: (code) => { if (code === 'not_found') panel.textContent = 'Aucun Agent n’est encore disponible.' },
    })
    iframe.src = embed.url
  }
  embed.send({ text: 'Discutons de cette note', attachments: [{ kind: 'cyfs-path', path: notePath }] })
}

export function closePanel(panel: HTMLElement) {
  embed?.dispose()
  embed = null
  panel.replaceChildren()
}
```

Cet exemple utilise `no_write` : ce qui se dit pendant la discussion sur la note n’entre pas dans la mémoire à long terme de l’Agent.

Autres références :

- « Discuter avec l’agent » dans Text Editor : `AgentPanel` dans `src/apps/text_editor/src/ui/App.tsx` intègre la conversation à côté de la zone d’édition et envoie le document courant en pièce jointe.
- Le test de bout en bout de Desktop `src/frame/desktop/tests/e2e/pages/conversation-embed.spec.ts` : une fausse page d’application qui ne fait qu’envoyer et recevoir des messages selon le protocole, et qui couvre l’envoi de messages, la réponse aux questions de l’Agent, l’arrêt d’un tour et les refus.

## Implémentation

- `../buckyos-websdk/src/app-frame.ts` : `ConversationEmbed`, `ConversationEmbedHost`, les constantes du protocole, la validation des messages et les limites, `originInZone`
- `../buckyos-websdk/src/content.ts` : `TransferableContentRef` et `isTransferableRef`
- `../buckyos-websdk/tests/conversation_embed.test.ts` : tests unitaires du protocole
- `src/frame/desktop/src/main.tsx` : la route `/embed/conversation`
- `src/frame/desktop/src/components/conversation/embed/ConversationEmbedApp.tsx` : la page de conversation système : vérification de l’intégrateur, détermination de l’application à partir de l’origine, résolution de `target`, envoi, état et tours
- `src/frame/desktop/src/components/conversation/agentSessions.ts` : la marque `ui.source` de la session
- `src/frame/desktop/src/app/messagehub/conversationBackend.ts` : Agent par défaut, liste des sessions, envoi des messages et des pièces jointes
- `src/frame/desktop/src/api/app_mgr.ts` : la liste des applications et les noms d’hôte web
- `src/frame/desktop/tests/e2e/pages/conversation-embed.spec.ts` : test de bout en bout
- `src/apps/text_editor/src/ui/App.tsx` : l’exemple `AgentPanel`
- `src/kernel/buckyos-api/src/msg_center_client.rs` : `SessionMemoryMode`
- `src/kernel/buckyos-api/src/rbac_config.rs` : la politique d’autorisations du rôle `app`
- `src/frame/msg_center/src/owner_session.rs` : les vérifications d’identité et d’autorisations pour la lecture et l’écriture des sessions
