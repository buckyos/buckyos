function Stay({ row, isChild, Field, Amount, Action }) {
  return (
    <article className="stay">
      <header><span><Field name="date" /></span><Action name="more" /></header>
      {!isChild && <Field name="thumbnail" />}
      <h3><Action name="fold" /><Field name="title" /></h3>
      <footer><Field name="status" /><Amount prefix={isChild && row.billing === "included" ? "分摊" : ""} /><Field name="assignee" /></footer>
    </article>
  )
}

function render(ctx) {
  const { row, Field, Amount, Action, DefaultCard } = ctx
  if (row.kind === "lodging") return Stay(ctx)
  if (row.kind === "transport") return (
    <article className="pass">
      <header><Field name="kind" /><Field name="date" /><Action name="more" /></header>
      <h3><Action name="fold" /><Field name="title" /></h3>
      <footer><Field name="status" /><Amount /><Field name="assignee" /></footer>
    </article>
  )
  if (row.kind === "ticket") return (
    <article className="ticket">
      <div><Field name="date" /><h3><Field name="title" /></h3><Field name="assignee" /></div>
      <div className="stub"><Field name="status" /><Amount /><Action name="more" /></div>
    </article>
  )
  return <DefaultCard />
}
