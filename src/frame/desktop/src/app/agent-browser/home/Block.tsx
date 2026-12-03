/* A block of home: a titled section with its entries in the title row. */

import type { ReactNode } from 'react'

export type BlockName = 'status' | 'tasks' | 'cards' | 'signins' | 'sources' | 'stats'

export function Block({ name, title, actions, children }: { name: BlockName; title: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <section className="ab-block" data-block={name} data-testid={`ab-home-${name}`} aria-labelledby={`ab-block-${name}-title`}>
      <header className="ab-block-head">
        <h2 id={`ab-block-${name}-title`}>{title}</h2>
        {actions ? <div className="ab-block-actions">{actions}</div> : null}
      </header>
      {children}
    </section>
  )
}
