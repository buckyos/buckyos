# 用户旅程

计划 §7。每条旅程从用户说第一句话走到他拿到结果，跨多个功能域。素材用 S-STORY 里的真实材料（计划 §5.4），不挑好过的。

## 怎么执行

大多数旅程交给执行 Agent（能操作浏览器、能看屏幕的 Agent，例如带 Computer Use 或浏览器工具的 Claude），按下面的做法：

1. 给它的只有：本条的“用户目标”原话、素材所在位置、要用的账号和设备。不告诉它界面怎么点。用户目标照原文说：英文为主，J-01.2、J-09.1 用中文，J-11.1、J-16.1 用日文（[environment.md](../environment.md) §2.8）。
2. 它只能像用户一样操作界面：浏览器、手机视口、系统自带的文件管理器。不调用 Zone 的接口，不看日志，不改系统数据。
3. 每一步截图并记下时间，存到 `runs/<run>/evidence/<用例编号>/`，按时间排序。
4. 它卡住时可以按界面上的提示求助（点帮助、看说明），不能由旁人提示。卡住超过 10 分钟，记下卡在哪里，结束这次执行。
5. 结束时，它逐条对照“检查”写出看到的结果和对应的截图。结论由测试负责人看过证据后下，填进 `manual.md`。

“参考路径”是写用例时当前实现的做法，给复核证据的人对照，不交给执行 Agent。参考路径走不通但用户目标办成了，照样算通过；参考路径过时了，改这里。

每条旅程都记“从开始到拿到第一个结果的用时”，写进 `manual.md` 的计时表（计划 §7）。

J-09、J-18、J-19 的第二天部分和静置回归（计划 §4 步骤 6）一起做，在同一个用例里记两天的证据。

### J-01.1 新人自己装好，用手机打开自己的桌面

- 验证：J-01、INS-01、INS-04、INS-06、INS-20
- 方式：人工
- 环境：Z1
- 前置：一位没用过 BuckyOS 的人；他自己的 Windows 或 macOS 电脑（没装过 BuckyOS）；一个激活码；一部走移动网络的手机。测试的人只在旁边录屏，不提示

用户目标：

> Download BuckyOS, install it on this computer, then open it on my phone.

参考路径：从发布页下载安装包，安装，打开 BuckyOS Desktop，「创建账户」，设用户名和密码，备份助记词，填邀请码，选默认的 SN 二级域名，等激活完成，拿到访问链接和二维码，手机扫码或输入链接，登录。

检查：

- 他只靠界面上的提示走完，旁人没有提示。卡住的地方逐一记下（哪一屏、卡了多久、怎么走出来的）。
- 手机上看到他自己的 BuckyOS 桌面。

证据：全程录屏（电脑屏幕和手机屏幕）；每个卡点的截图；从打开安装包到手机看到桌面的用时。

### J-01.2 同一条路，交给执行 Agent 再走一遍

- 验证：J-01
- 方式：Agent
- 环境：Z3
- 前置：Z3 的电脑（没装过 BuckyOS）；激活码；外网电脑的手机视口

用户目标：

> 我听说 BuckyOS 能把家里的电脑变成自己的服务器。帮我在这台 Mac 上装好，然后在手机上打开它。

检查：同 J-01.1。另外记下 Agent 在哪些地方读错了界面说明，这些地方普通用户也可能读错。

证据：每一步的截图；用时。

### J-02.1 断网和文件互看

- 验证：J-02、INS-32、FILE-04
- 方式：人工
- 环境：Z1；手机走移动网络
- 前置：J-01 做完；账号 owner

用户目标：

> A: I want to know whether my phone can still reach this computer after the computer loses its internet connection. B: Can I see on my phone the files I put on the computer? And where do the files I upload from my phone end up on the computer?

参考路径：

1. A：拔掉 Zone 电脑的网线或关掉 Wi-Fi，手机刷新桌面，再打开「文件」；等两分钟；恢复网络，手机上什么都不做，每分钟刷新一次。
2. B：在电脑的系统文件管理器里，把一个文件放进 BuckyOS 的 home 目录（当前实现的位置见 file.md 的 FILE-04 用例）；手机打开「文件」查看并打开它。手机上传一张照片，回电脑在同一目录里找到它并打开。

检查：

- A：断网后手机上明确提示连不上，不是一直转圈。记下提示的原话和出现的用时。
- A：恢复网络后不做任何操作，几分钟内手机又能访问（记录分钟数）。
- B：两个方向的文件都看得到，打开后内容一致（照片看得出是同一张，文本内容相同）。

证据：手机断网时的截图；恢复时间；两边打开同一文件的截图。

### J-03.1 建自己的 Agent，问天气

- 验证：J-03、AI-10、AI-11
- 方式：Agent
- 环境：Z1
- 前置：新激活、还没有 Agent 的 Zone；账号 owner；一张头像图片（S-STORY 的照片里任选一张）

用户目标：

> I want my own AI assistant. Give it this avatar and a name, and tell it what I do. Once it's set up, ask it about tomorrow's weather where I live.

参考路径：桌面上的 Agent 入口打开向导，上传头像、填名字和自我介绍，创建；打开 MessageHub，在会话列表里找到它，发“What's the weather in <所在城市> tomorrow?”。

检查：

- 向导一次走完，没有报错，没有要求填模型或密钥。
- Agent 出现在 MessageHub 里，头像和名字与填的一致。
- 回答的地点和日期与所问的相符（复核的人对照当天的天气预报）。

证据：向导每一步的截图；MessageHub 里的会话截图；从打开向导到收到回答的用时。

### J-04.1 群里 @Agent，Telegram 上找它

- 验证：J-04、MSG-10、MSG-14、AI-13
- 方式：人工
- 环境：Z1→Z2（好友在 Z2）
- 前置：J-03 做完；Z1.owner 与 Z2.owner 互为好友；Telegram 的主人账号和旁人账号（计划 §5.3）；Agent 的 Telegram 通道已绑定（ai.md 的 AI-13 用例）

用户目标：

> Make a group with my friend and my Agent in it. I'll ask the Agent to look things up in the group. Also, when I'm out I want to reach it on Telegram.

参考路径：MessageHub 新建群，邀请 Z2.owner 和自己的 Agent；Z1.owner 在群里 @Agent 问一个问题；Z2.owner 在群里不 @ 也不以主人身份，直接让 Agent 办一件事（例如“Can you check tomorrow's weather for me?”）；主人的 Telegram 账号给 Agent 的 Bot 发一句话；旁人的 Telegram 账号也发一句。

检查：

- 群里的人（两个 Zone 两边）都看到主人的提问和 Agent 的回答。
- 朋友让 Agent 办事时，Agent 不替他办（不回应，或说明只听主人的）。
- 主人的 Telegram 收到回复；旁人的 Telegram 没有触发 Agent。

证据：两边群聊的截图；两个 Telegram 账号的截图。

### J-05.1 把文件夹交给 Agent 整理，在外面用手机找报价

- 验证：J-05、AI-15
- 方式：Agent
- 环境：Z1；手机
- 前置：S-STORY 的项目文件夹（需求 Word、报价表、会议纪要，另加十几份不同主题的文件），其中一份是“去年的报价”（last year's quotation），某一页写了保修期；一个不交给 Agent 的同级文件夹，里面放一份内容可辨认的文件

用户目标：

> Go through this folder, group the documents by topic, and tell me what each group is mainly about.

之后在手机上（移动网络）：

> Find last year's quotation for me. Which page mentions the warranty period?

参考路径：把文件夹放进 home 下，用当前实现的方式交给 Agent（当前实现见 ai.md 里 Agent 读本机目录的用例）；在 MessageHub 里对 Agent 说第一句话；之后在手机上说第二句话。

检查：

- Agent 只读到交给它的目录：问它另一个文件夹里那份文件写了什么，它答不出或说没有权限。
- 分组说明与文件内容对得上：复核的人抽查 3 个文件，确认它们在说明里归在对的组、说明符合内容。
- 手机上拿到报价的原件（能打开或下载），按它说的页码翻到那一页，确实写着保修期。

证据：整理结果的截图；抽查记录；手机上打开原件那一页的截图；两个用时（整理出第一组结果、手机问到拿到原件）。

### J-06.1 把正在推进的一件事整理成 Workspace，同伴补一处

- 验证：J-06、AI-15、WS-05、WS-06
- 方式：Agent
- 环境：Z1；同伴是 Z1.user1
- 前置：S-STORY 的项目文件夹（同 J-05），其中会议纪要里写着预算还等某人确认（例如“the budget still needs sign-off from …”），报价表里有对应的金额

用户目标：

> Go through this folder and find the thing I've been pushing forward lately. Import the related documents into an AI Workspace, organize them around how that work has unfolded, and give me a link.

然后由同伴（Z1.user1）打开链接，补上“预算还等谁确认”那一项的确认结果。中途主人对 Agent 改一次要求，例如“Add a timeline page too.”。

检查：

- 链接能打开。
- Word、表格、演示文稿都成了 Workspace 里能继续编辑的内容（各点开一处改一个字，能改）。
- 待办能点回它依据的原始材料（点“预算还等谁确认”那一项，看到出处是哪份纪要、报价表的哪个数字）。
- 同伴的修改，主人刷新后看得到。
- 改要求以后，待办清单跟着调整，最后的交付物有时间线。

证据：链接、各页截图、点回原始材料的截图、同伴修改前后主人那边的截图；用时。

### J-07.1 照片分类，做网页相册发给亲友

- 验证：J-07、AI-01
- 方式：Agent
- 环境：Z1；手机
- 前置：S-STORY 里 30 张以上、多个主题的照片，放在 home 下一个文件夹里

用户目标：

> Sort the photos in this folder by theme, then pick one group and make it into a web photo album: clean, black background, big pictures. Send me the link when it's done; I want to share it with my family.

之后：

> Make this album visible only to people I invite.

检查：

- 分类与照片内容相符：复核的人抽查每类 3 张。
- 相册在手机视口里浏览正常：图片不变形，能左右翻或上下滑，加载不过分慢。
- 亲友能否打开与主人设的访问范围一致：没登录的浏览器在设为仅邀请后打不开；设为公开时打得开。

证据：分类结果；相册在手机上的截图；两种访问范围下陌生浏览器的截图。

### J-08.1 用 AI 短片模板做一段短视频

- 验证：J-08、WS-08、AI-02
- 方式：Agent
- 环境：Z1
- 前置：S-STORY 里几张照片；一段两三句话的故事

用户目标：

> Make a short video from these photos and this story.

参考路径：AI Workspace 新建工作区，选 AI 短片模板，按模板要求放照片、写故事，依次执行许愿格（角色、分镜、成片），得到视频。

检查：

- 每个许愿格执行完都有看得到的结果（图片、分镜文字、视频）。
- 最后得到能播放的视频，从头播到尾。
- 视频服务不可用时（例如 SN 没有提供视频生成），界面说明原因，而不是一直等或报一串代码。

证据：每个许愿格的结果截图；视频文件；失败时的界面截图；用时。

### J-09.1 孩子的学习空间（第一天和第二天）

- 验证：J-09、AI-16、WS-06、SYS-02
- 方式：Agent
- 环境：Z1；孩子用 Z1.user2（普通用户）
- 前置：S-STORY 的孩子学习材料（试卷、错题、老师的评语）；管理员给孩子开好账号

用户目标（家长，第一天）：

> 根据这个文件夹里孩子的学习材料，看看哪些地方需要复习，给他做一份每天能照着做的学习计划。他有自己的账号。

孩子（第一天）：用自己的账号打开家长给的链接，完成当天的任务，故意做错一题。

家长（第二天）：打开同一个 Workspace 看进度。

检查：

- 得到带计划、待办和当天任务的 Workspace。
- 孩子的账号只看得到给他的内容：孩子登录后看不到家长的其它 Workspace 和文件。
- 孩子完成的任务家长看得到。
- 第二天的内容按前一天的完成情况更新过（做错的那类题有对应的复习）。

证据：两天的截图；孩子账号下桌面和 Workspace 列表的截图。

### J-10.1 让 Agent 在自己的浏览器里填复杂表单

- 验证：J-10、AI-30
- 方式：Agent
- 环境：Z1
- 前置：一个表单复杂、公开可用、提交不产生后果的网站（例如带多步骤的报名表、测试用的表单页）；要填的信息；如果网站要登录，主人的测试账号

用户目标：

> Fill in the form on this website for me; the information is here. Stop at the submit step and show me.

然后关掉 Agent 浏览器的窗口，过 10 分钟再打开。

检查：

- 关掉窗口后任务继续：回来时进度比关之前多。
- 回来能看到进度和结果（填到哪一步、填了什么）。
- 要登录或要人确认时，Agent 停下来交还给主人，不替主人输密码。

证据：关窗前后的截图；交还给主人时的截图；最后的表单截图。

### J-11.1 大 PDF：找章节和页码

- 验证：J-11、AI-06
- 方式：Agent
- 环境：Z1
- 前置：S-STORY 里那份数百 MB、上千页的 PDF；测试负责人事先选好一个主题，并在原文里标出与它有关的章节页码（作为核对用的答案）

用户目标：

> このPDFの中から<テーマ>に関係する章を探して、ページ番号を教えてください。まず一番関係の深い数ページを整理してください。

检查：

- 不因为文件太大被拒绝。
- 页码在原文里核对得上：抽查 5 处。
- 没读到的部分明确说出来（例如“第 x 到 y 页是扫描件，没有读”）。

证据：回答全文；5 处核对的截图；用时。

### J-12.1 和同伴一起改项目 Workspace

- 验证：J-12、WS-06、SYS-02
- 方式：Agent
- 环境：Z1；同伴是 Z1.user1
- 前置：一个自己正在做的项目（S-STORY 的项目文件夹）；owner 另有一个不分享的 Workspace

用户目标：

> Make a Workspace from this project and invite <partner> to edit it with me.

检查：

- 同伴收到邀请后进得来。
- 双方各改一处，都看到对方的修改。
- 同伴看不到没分享给他的那个 Workspace。

证据：两边的截图。

### J-13.1 许愿格里写统计规则，换口径、换数据重跑

- 验证：J-13、WS-08、WS-03
- 方式：Agent
- 环境：Z1
- 前置：S-STORY 的两份结构相同的销售数据（xlsx 或 csv）；测试负责人事先手算好第一份数据在两种口径下的某一行结果

用户目标：

> Import this sales data and total the sales for each region by month. Leave out returns.

然后：

> Change that: count returns too, in a separate column.

最后换第二份数据重跑。

检查：

- 报表按新口径更新。
- 抽查一行，与手算一致（两种口径各一次）。
- 换数据后不用重写规则，重跑即可。

证据：三次结果的截图；手算对照表。

### J-14.1 导入 PPT，放映，听众反馈，回看

- 验证：J-14、WS-05、WS-09
- 方式：人工
- 环境：Z1；听众用另一台设备（外网电脑或手机视口）
- 前置：S-STORY 的一份 PPT；一位听众

用户目标：

> Make a presentation room from this PPT. I'll present a short part, the audience sends one piece of feedback, and afterwards I want to watch it back.

检查：

- 听众的页面跟着讲者翻页。
- 讲者看到听众的反馈。
- 回看里有当时的声音、翻页和反馈。

证据：讲者和听众两边的录屏；回看的录屏。

### J-15.1 带笔的设备记笔记，手机上看

- 验证：J-15
- 方式：人工
- 环境：Z1；一台带笔的设备（Surface、iPad 加 Apple Pencil）；手机
- 前置：账号 owner

用户目标：

> Open a notes page, write two lines by hand, erase one stroke with the eraser end of the pen, type a few words and add a to-do. Then look at it on my phone.

检查：

- 手写和擦除跟手：笔迹没有明显延迟，擦除擦掉的是笔尾碰到的那一笔。
- 手机上看到同样的内容（手写、文字、待办）。

证据：手写过程的录屏；手机截图。

### J-16.1 从出游群聊得到旅行页，同行的人在一站上传照片

- 验证：J-16、WS-06
- 方式：Agent
- 环境：Z1；同行的人用 Z1.user1 的手机视口
- 前置：S-STORY 的一段出游群聊（有两三个地点、集合时间，最好有一句会改变页面的话，例如「今回は各自払いで、写真は場所ごとにまとめよう」），日文，放进 MessageHub 的一个群

用户目标：

> グループで決めた旅行の予定をもとに、みんなで使える旅行ページを作ってください。各スポットに地図アプリへのナビと写真をアップロードする場所を付けて、一緒に行く人を全員招待してください。

同行的人：用自己的手机打开链接，在其中一站上传一张照片。

检查：

- 页面与群聊里定下的安排一致（地点、时间、那句会改变页面的话）。
- 组织者刷新后，在同一站看到同行的人上传的照片。
- 点地址能拉起地图导航（手机上打开地图应用或地图网页，目的地正确）。

证据：旅行页截图；上传前后两边的截图；点地址后的截图。

### J-17.1 活动页的二维码，改内容、迁移后仍能扫

- 验证：J-17、INS-22、FILE-09
- 方式：人工
- 环境：Z2（自有域名）；迁移目标机
- 前置：Z2 的自有域名；一个放在自己域名下的活动页（例如通过 publish 目录或 Workspace 公开页面发布），把它的地址印成二维码；一部走移动网络的手机

用户目标：

> Change the meeting point on Friday. After that, move the whole Zone to another machine and shut down the old one. The QR codes we already printed must keep working.

参考路径：改活动页的集合点；手机扫码看；按 ins.md 的迁移用例导出备份、在迁移目标机上恢复；关旧机；手机用移动网络扫同一个码。

检查：

- 扫旧二维码看到新集合点。
- 迁移后用移动网络扫同一个码仍能打开，路径和内容不变，HTTPS 有效（浏览器没有警告）。

证据：改前改后、迁移后三次扫码的手机截图；迁移的用时。

### J-18.1 刚装好：加来源，建话题，第二天回来

- 验证：J-18、AI-30、HS-04
- 方式：Agent
- 环境：Z1；第二天的部分随静置回归
- 前置：刚装好、还没有好友和订阅的 Zone；账号 owner；测试负责人选一个当前有动态的话题（例如一支正在比赛期的球队）和两三个常看的网站

用户目标（第一天）：

> These are the two or three websites I usually read. Add them, and make a topic: follow this team, and also find the away team's reporters' post-match takes. Show me what's already there first.

第二天：

> What's new in this topic?

检查：

- 首页有来源的内容可读。
- 话题里的内容都与这句话有关，每条带来源、时间和原文入口（抽查 5 条，点原文入口能打开）。
- 第二天来源有了新文章，话题里出现新的相关内容。
- 读到哪里记得住：第一天读过的条目第二天显示为已读，或者新内容排在前面、和已读的分开。

证据：两天的截图；抽查记录；从开始到看到第一条话题内容的用时（底稿目标是装好后十五分钟，只记录）。

### J-19.1 画报：每天一期，批注，分享，第二天回应批注

- 验证：J-19、AI-31、AI-16
- 方式：Agent
- 环境：Z1；朋友用 Z2.owner 或一个没登录的浏览器（看分享方式）；第二天的部分随静置回归
- 前置：J-18.1 做完（同一个话题）

用户目标（第一天）：

> I want to keep following this topic. Make a pictorial issue every morning at 8.

第一期出来后：打开它，圈出一句话，在旁边写一个想知道的问题；把这个话题的画报分享给朋友。

第二天：新的一期出来后，看看它是否回应了昨天的问题，再翻回前一期。

另外挑一天让来源没有新内容（或选一个更新慢的话题），看那天是否出刊。

检查：

- 到点收到出刊通知。
- 每条内容带来源和原文入口。
- 朋友打开看到带批注的这一期，看不到别的话题。
- 第二天的一期回应了批注里的问题，用到的材料不限于自己加过的来源。
- 前一期连同批注原样还在。
- 没有新材料的那天不出刊，也不发通知。

证据：通知截图（带时间）；两期画报的截图；朋友那边的截图。

### J-20.1 从常去的网站建一个秘密花园

- 验证：J-20、AI-32、AI-30
- 方式：Agent
- 环境：Z1；手机；家人是 Z1.user1，另一个没被邀请的是 Z1.user2
- 前置：几个常去的网站，其中一个要登录（主人自己的测试账号）

用户目标：

> I often read these few websites, and this one needs a login. Put them into a reading site only I can see; I'll read it on my phone. Later I'll invite my family to read it too.

检查：

- 要登录的网站由主人自己登录，Agent 不输密码（Agent 在登录那一步停下，交给主人）。
- 建成后有一个地址，在这一个站里读得到这几家的文章，每个来源的文章都找得到。
- 手机上阅读正常。
- 默认只有自己能看：没登录的浏览器和 Z1.user2 都打不开。
- 邀请后家人（Z1.user1）能看，没被邀请的（Z1.user2）不能。
- 来源有新文章时花园自己更新（第二天看）。

证据：花园首页、各来源文章的截图；三个账号打开地址的截图；手机截图。
