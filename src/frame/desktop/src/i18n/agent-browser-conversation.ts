/* Text of the Agent Browser's conversation side: the conversation, letting the Agent continue, and the entries from other apps. */

export const agentBrowserConversationEn: Record<string, string> = {
  'agentBrowser.session.title': 'Browser',

  'agentBrowser.chat.with': 'Conversation with {{name}}',
  'agentBrowser.chat.close': 'Close the conversation',
  'agentBrowser.chat.unread': 'New messages',
  'agentBrowser.chat.loading': 'Opening the conversation…',
  'agentBrowser.chat.unavailable': 'Your conversations cannot be reached right now.',
  'agentBrowser.chat.unavailableHint': 'You can keep browsing. Try again to talk to {{name}}.',
  'agentBrowser.chat.bindFailed': 'The conversation with {{name}} could not be opened.',
  'agentBrowser.chat.empty': 'Tell {{name}} what you want done. It works in this browser and asks here when it needs something from you.',
  'agentBrowser.chat.input': 'Message {{name}}…',
  'agentBrowser.chat.readOnly': 'Nothing can be sent in this conversation.',

  'agentBrowser.continue.title': 'Let {{name}} continue',
  'agentBrowser.continue.body': '{{name}} gets the page back and goes on from the page as it is now, with this message.',
  'agentBrowser.continue.message': 'Message to {{name}}',
  'agentBrowser.continue.default': 'Done, please continue.',
  'agentBrowser.continue.defaultOwn': 'I am done here, please continue.',
  'agentBrowser.continue.empty': 'Without a message {{name}} only gets the page back.',
  'agentBrowser.continue.confirm': 'Continue',

  'agentBrowser.error.message_not_sent': 'The page went back, but the message to the Agent was not sent. Tell it in the conversation.',

  'agentBrowser.entry.session': 'This is the conversation of {{name}}’s browser',
  'agentBrowser.entry.open': 'Open browser',
  'agentBrowser.entry.working': '{{name}} is using the browser',
  'agentBrowser.entry.view': 'View',
}

export const agentBrowserConversationZh: Record<string, string> = {
  'agentBrowser.session.title': '浏览器',

  'agentBrowser.chat.with': '和 {{name}} 的对话',
  'agentBrowser.chat.close': '收起对话',
  'agentBrowser.chat.unread': '有新消息',
  'agentBrowser.chat.loading': '正在打开对话…',
  'agentBrowser.chat.unavailable': '现在读不到你的对话。',
  'agentBrowser.chat.unavailableHint': '可以继续浏览。要和 {{name}} 说话时再试一次。',
  'agentBrowser.chat.bindFailed': '没能打开和 {{name}} 的对话。',
  'agentBrowser.chat.empty': '告诉 {{name}} 你要办什么。它在这个浏览器里操作，需要你补充时会在这里问。',
  'agentBrowser.chat.input': '发消息给 {{name}}…',
  'agentBrowser.chat.readOnly': '这个对话里不能发消息。',

  'agentBrowser.continue.title': '让 {{name}} 继续',
  'agentBrowser.continue.body': '网页还给 {{name}}，这句话一起发给它，它从网页现在的样子接着做。',
  'agentBrowser.continue.message': '发给 {{name}} 的话',
  'agentBrowser.continue.default': '填好了，继续',
  'agentBrowser.continue.defaultOwn': '我操作完了，继续',
  'agentBrowser.continue.empty': '不写的话，{{name}} 只拿回网页。',
  'agentBrowser.continue.confirm': '继续',

  'agentBrowser.error.message_not_sent': '网页已经还回去，但给 Agent 的消息没发出去。到聊天框里再跟它说一遍。',

  'agentBrowser.entry.session': '这是 {{name}} 的浏览器的对话',
  'agentBrowser.entry.open': '打开浏览器',
  'agentBrowser.entry.working': '{{name}} 正在使用浏览器',
  'agentBrowser.entry.view': '查看',
}
