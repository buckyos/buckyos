/* Text a web App window shows while the desktop signs the user into the App. */

export const appLaunchEn: Record<string, string> = {
  'appLaunch.opening': 'Opening {{title}}…',
  'appLaunch.accessDenied': 'You do not have access to {{title}}.',
  'appLaunch.invalidTarget': 'Unable to open {{title}}.',
  'appLaunch.sessionInactive': 'Your sign-in could not be confirmed, so {{title}} was not opened.',
  'appLaunch.failed': '{{title}} could not be opened right now.',
  'appLaunch.starting': '{{title}} is starting. Please wait…',
  'appLaunch.timeout': '{{title}} has not finished starting.',
  'appLaunch.notRunning.deploy_failed': '{{title}} could not be installed on its device.',
  'appLaunch.notRunning.start_failed': '{{title}} failed to start.',
  'appLaunch.notRunning.stopped': '{{title}} is stopped. Start it in App Service to open it.',
  'appLaunch.diagnostics': 'View diagnostics',
}

export const appLaunchZh: Record<string, string> = {
  'appLaunch.opening': '正在打开 {{title}}…',
  'appLaunch.accessDenied': '你没有使用 {{title}} 的权限。',
  'appLaunch.invalidTarget': '无法打开 {{title}}。',
  'appLaunch.sessionInactive': '无法确认你的登录状态，{{title}} 没有打开。',
  'appLaunch.failed': '暂时无法打开 {{title}}。',
  'appLaunch.starting': '{{title}} 正在启动，请稍候…',
  'appLaunch.timeout': '{{title}} 还没有启动完成。',
  'appLaunch.notRunning.deploy_failed': '{{title}} 没能在所在设备上部署。',
  'appLaunch.notRunning.start_failed': '{{title}} 启动失败。',
  'appLaunch.notRunning.stopped': '{{title}} 已停止，在应用服务里启动后才能打开。',
  'appLaunch.diagnostics': '查看诊断',
}
