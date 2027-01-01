// Frame order and captions of the README GIFs in doc/images/.
// A deck named `tour` becomes readme-tour.gif, readme-tour.zh_CN.gif and readme-tour.fr.gif.
// `file` and `phones` name frames written by capture.mjs; `cap` is [title, description] per language.
export const decks = {
  tour: {
    seconds: 2.8,
    frames: [
      { file: 'desktop.png', cap: {
        en: ['Desktop', 'Your own cloud desktop. Open it from any browser.'],
        zh_CN: ['桌面', '属于你自己的云桌面，任何浏览器都能打开'],
        fr: ['Bureau', 'Votre bureau cloud personnel, depuis n’importe quel navigateur.'] } },
      { file: 'chat-result.png', cap: {
        en: ['Personal Agent', 'Ask in plain words. It does the work and hands back the result.'],
        zh_CN: ['个人 Agent', '用大白话交代一件事，它去办，办完把结果交回来'],
        fr: ['Agent personnel', 'Demandez simplement : il fait le travail et vous remet le résultat.'] } },
      { file: 'aiws-analysis.png', cap: {
        en: ['AI Workspace', 'One sentence in a wish block becomes tables, a chart and a summary.'],
        zh_CN: ['AI 工作区', '在许愿格里写一句话，得到表格、图表和分析结论'],
        fr: ['AI Workspace', 'Une phrase dans un bloc de vœu devient tableaux, graphique et synthèse.'] } },
      { file: 'homestation.png', cap: {
        en: ['HomeStation', 'Your posts, the people you follow, and articles your Agent collects.'],
        zh_CN: ['HomeStation', '你发的动态、你关注的人，还有 Agent 替你收集的文章'],
        fr: ['HomeStation', 'Vos publications, vos abonnements et les articles que votre Agent collecte.'] } },
      { file: 'browser-page.png', cap: {
        en: ['Agent Browser', 'A browser your Agent works in. Open pages yourself or hand it a task.'],
        zh_CN: ['Agent 浏览器', 'Agent 干活用的浏览器：你可以自己开网页，也可以把任务交给它'],
        fr: ['Agent Browser', 'Le navigateur de votre Agent : ouvrez une page ou confiez-lui une tâche.'] } },
      { file: 'files-photos.png', cap: {
        en: ['Files', 'Photos and documents stay on your own machine. Browse, preview, share.'],
        zh_CN: ['文件', '照片和文档都存在你自己的机器上，可浏览、预览、分享'],
        fr: ['Fichiers', 'Photos et documents restent sur votre machine : parcourir, prévisualiser, partager.'] } },
      { file: 'ai-center-routing.png', cap: {
        en: ['AI Center', 'Choose which model handles each kind of work.'],
        zh_CN: ['AI 中心', '每一类工作交给哪个模型，由你决定'],
        fr: ['Centre IA', 'Choisissez quel modèle traite chaque type de travail.'] } },
      { phones: ['m-home.png', 'm-chat.png', 'm-homestation.png'], cap: {
        en: ['On your phone', 'The same desktop, chat and feed, laid out for a small screen.'],
        zh_CN: ['手机上也一样', '同一套桌面、聊天和动态，自动适配小屏幕'],
        fr: ['Sur votre téléphone', 'Le même bureau, la même messagerie, le même fil, adaptés au petit écran.'] } },
    ],
  },
  agent: {
    seconds: 3,
    frames: [
      { file: 'chat-top.png', cap: {
        en: ['Start with a message', 'Tell your Agent what you need, the way you would tell a colleague.'],
        zh_CN: ['从一句话开始', '像交代同事一样，把要办的事告诉你的 Agent'],
        fr: ['Un simple message', 'Dites à votre Agent ce qu’il vous faut, comme à un collègue.'] } },
      { file: 'chat-ask.png', cap: {
        en: ['It asks before it guesses', 'Questions arrive as cards. One tap answers them.'],
        zh_CN: ['先问清楚，再动手', '问题以卡片形式发来，点一下就能回答'],
        fr: ['Il demande avant de deviner', 'Les questions arrivent sous forme de cartes : un clic pour répondre.'] } },
      { file: 'chat-result.png', cap: {
        en: ['It delivers', 'The finished plan comes back in the chat, with the file attached.'],
        zh_CN: ['把结果交回来', '做好的方案直接发回聊天里，文件附在后面'],
        fr: ['Il livre', 'Le plan terminé revient dans la conversation, fichier joint.'] } },
      { file: 'agent-goals.png', cap: {
        en: ['Goals and skills', 'Standing goals run on a schedule. Skills give it new abilities.'],
        zh_CN: ['Goal 与 Skill', '长期目标按计划自动推进，Skill 让它学会新本事'],
        fr: ['Objectifs et compétences', 'Les objectifs permanents s’exécutent selon un horaire ; les skills ajoutent des capacités.'] } },
      { file: 'agent-home.png', cap: {
        en: ['Memory and sessions', 'See what your Agent remembers and what it is working on.'],
        zh_CN: ['记忆与会话', '它记住了什么、正在忙什么，一目了然'],
        fr: ['Mémoire et sessions', 'Voyez ce dont votre Agent se souvient et ce sur quoi il travaille.'] } },
      { file: 'browser-home.png', cap: {
        en: ['Its own browser', 'Reading sources, to-dos, and the sites it is signed in to.'],
        zh_CN: ['它自己的浏览器', '阅读源、待办，以及它已登录的网站'],
        fr: ['Son propre navigateur', 'Sources de lecture, tâches à faire et sites où il est connecté.'] } },
    ],
  },
  workspace: {
    seconds: 3.2,
    frames: [
      { file: 'aiws-templates-demo.png', cap: {
        en: ['Start from a template', 'Project workspace, business analysis, short film workflow, long read, and more.'],
        zh_CN: ['从模板开始', '项目工作区、经营分析、短片制作、长文阅读等'],
        fr: ['Partir d’un modèle', 'Espace projet, analyse d’activité, court-métrage, lecture longue, et plus.'] } },
      { file: 'aiws-fit.png', cap: {
        en: ['One canvas', 'Data, notes, charts and wish blocks sit side by side and link up.'],
        zh_CN: ['一张画布', '数据、笔记、图表和许愿格摆在一起，彼此相连'],
        fr: ['Un seul canevas', 'Données, notes, graphiques et blocs de vœu côte à côte, reliés entre eux.'] } },
      { file: 'aiws-analysis.png', cap: {
        en: ['Wish blocks', 'Describe the result. The Agent writes a macro and fills in the canvas.'],
        zh_CN: ['许愿格', '描述你想要的结果，Agent 写好宏，把内容填进画布'],
        fr: ['Blocs de vœu', 'Décrivez le résultat : l’Agent écrit une macro et remplit le canevas.'] } },
    ],
  },
  zone: {
    seconds: 3,
    frames: [
      { file: 'files-documents.png', cap: {
        en: ['Files', 'Everything you keep, in folders on your own machine.'],
        zh_CN: ['文件', '你保存的一切，都在你自己机器的文件夹里'],
        fr: ['Fichiers', 'Tout ce que vous gardez, dans des dossiers sur votre propre machine.'] } },
      { file: 'preview-pdf.png', cap: {
        en: ['Preview', 'Open documents, images and media right in the desktop.'],
        zh_CN: ['预览', '文档、图片和音视频，在桌面里直接打开'],
        fr: ['Aperçu', 'Ouvrez documents, images et médias directement dans le bureau.'] } },
      { file: 'files-photos.png', cap: {
        en: ['Photos', 'Your pictures stay yours, reachable from every device.'],
        zh_CN: ['照片', '照片始终归你自己，每台设备都能访问'],
        fr: ['Photos', 'Vos images restent à vous, accessibles depuis tous vos appareils.'] } },
      { file: 'homestation.png', cap: {
        en: ['HomeStation', 'Publish from your own Zone and read what your Agent brings in.'],
        zh_CN: ['HomeStation', '从自己的 Zone 发布动态，阅读 Agent 带回来的内容'],
        fr: ['HomeStation', 'Publiez depuis votre propre Zone et lisez ce que votre Agent rapporte.'] } },
    ],
  },
  control: {
    seconds: 3,
    frames: [
      { file: 'ai-center-routing.png', cap: {
        en: ['Model routing', 'Decide which model handles chat, planning, coding, writing, research.'],
        zh_CN: ['模型路由', '聊天、规划、写代码、写作、调研，各用哪个模型由你定'],
        fr: ['Routage des modèles', 'Décidez quel modèle gère discussion, planification, code, rédaction, recherche.'] } },
      { file: 'ai-center-provider.png', cap: {
        en: ['Providers', 'Connect cloud model providers or run local models.'],
        zh_CN: ['Provider', '接入云端模型服务，也可以跑本地模型'],
        fr: ['Fournisseurs', 'Connectez des fournisseurs de modèles cloud ou exécutez des modèles locaux.'] } },
      { file: 'ai-center-usage.png', cap: {
        en: ['Usage', 'Every model call is recorded: who made it, which model, what it cost.'],
        zh_CN: ['用量', '每一次模型调用都有记录：谁调的、哪个模型、花了多少'],
        fr: ['Consommation', 'Chaque appel de modèle est enregistré : qui, quel modèle, quel coût.'] } },
      { file: 'settings-storage.png', cap: {
        en: ['Storage', 'See what each app keeps for you.'],
        zh_CN: ['存储', '每个应用替你存了什么，清清楚楚'],
        fr: ['Stockage', 'Voyez ce que chaque application conserve pour vous.'] } },
      { file: 'settings-appearance.png', cap: {
        en: ['Make it yours', 'Theme, language, Zone color and desktop background.'],
        zh_CN: ['按你的喜好来', '主题、语言、Zone 颜色和桌面背景'],
        fr: ['À votre image', 'Thème, langue, couleur de la Zone et fond d’écran.'] } },
    ],
  },
}
