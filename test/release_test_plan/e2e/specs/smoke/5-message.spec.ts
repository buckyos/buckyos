/**
 * SMOKE-5：给另一个 Zone 的好友发带图片的消息，收到回复（cases/smoke.md）。
 *
 * 本 Zone（RTP_ZONE）的 owner 和对端（RTP_PEER）的 owner 已经互为好友（MSG-01.1 做完）。
 * 只配了一个 Zone 调试时，对端换成本 Zone 的 user1（同 Zone 的用户天然是好友）。
 */
import { expect, test } from '../../lib/rt.ts'
import { describeSide, expectImageShown, identityOf, isFriend, openChat, peerSide, sendAndSee } from '../../lib/msg.ts'

test('SMOKE-5 给另一个 Zone 的好友发带图片的消息，收到回复', async ({ rt }) => {
  rt.covers('MSG-02', 'MSG-03')
  const image = rt.sample('S-MEDIA/image/photo.jpg')
  const peer = peerSide()
  const me = await rt.signIn('owner')
  const them = await rt.signIn(peer.role, { zone: peer.zone })
  const mine = await identityOf(me)
  const theirs = await identityOf(them)
  await rt.note('双方', `本端 ${describeSide(me.zone, 'owner')} ${mine.did}\n对端 ${describeSide(them.zone, peer.role)} ${theirs.did}`)

  if (peer.crossZone && !(await isFriend(me.page, theirs.did))) {
    rt.notRun(`${mine.name} 和 ${theirs.name}（${theirs.did}）还不是好友：先执行 MSG-01.1`)
  }

  await openChat(me.page, theirs.did)
  await openChat(them.page, mine.did)

  const text = rt.name('SMOKE-5 message with a photo')
  const out = await sendAndSee(me.page, them.page, text, [image])
  rt.timing('带图片的消息：发出到对方看到', out.ms, { from: me.zone, to: them.zone })
  const picture = out.received.getByRole('img', { name: 'photo.jpg', exact: true })
  await expectImageShown(picture)
  await rt.shot(them.page, '对端收到图片')

  const reply = rt.name('SMOKE-5 reply')
  const back = await sendAndSee(them.page, me.page, reply)
  rt.timing('回复：发出到本端看到', back.ms, { from: them.zone, to: me.zone })
  await expect(back.received).toContainText(reply)
  await rt.shot(me.page, '本端收到回复')
  await rt.shot(them.page, '对端会话')
})
