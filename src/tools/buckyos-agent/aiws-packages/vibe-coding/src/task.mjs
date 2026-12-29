function validTaskPart(value) {
  return /^[a-z][a-z0-9-]{0,47}$/.test(value) && !value.endsWith('-') && !/^(con|prn|aux|nul|com\d|lpt\d)$/.test(value)
}

export function validateTaskName(value) {
  const name = String(value ?? '').trim()
  if (!validTaskPart(name)) throw Error('任务英文名请用小写字母开头，最多 48 个字符，只用小写字母、数字和中划线，末尾不能是中划线，不能用系统保留名。')
  return name
}

export function validateHook(value) {
  const name = String(value ?? '').trim()
  if (name && !validTaskPart(name)) throw Error('请填写开发设备上已安装的工作树脚本短名，例如 buckyos。不要填路径、后缀或命令。')
  return name
}

function taskSlug(value) {
  return value.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '')
}

export function taskName(row) {
  if (row.任务英文名?.trim()) return validateTaskName(row.任务英文名)
  if (!row.分支?.trim()) return ''
  let name = taskSlug((row.仓库 ?? '') + '-' + row.分支)
  if (!/^[a-z]/.test(name)) name = 'task-' + name
  if (name.length > 48) name = name.slice(0, 48).replace(/-+$/, '')
  return validateTaskName(name)
}

export function planName(item) {
  return validateTaskName(('plan-' + (taskSlug(String(item.编号 ?? '')) || taskSlug(item._id))).slice(0, 48).replace(/-+$/, ''))
}

export function existingTaskName(row) {
  return row.任务英文名?.trim() || taskName(row)
}

export function checkTaskNames(rows, all) {
  for (const row of rows) {
    const name = validateTaskName(taskName(row))
    if (all.some((other) => other !== row && !other.样例 && existingTaskName(other) === name)) {
      throw Error('任务英文名 ' + name + ' 已被使用。请为每项任务设置独立的英文名。')
    }
  }
}
