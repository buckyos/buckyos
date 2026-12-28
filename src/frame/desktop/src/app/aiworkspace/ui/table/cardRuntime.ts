import { CARD_ACTIONS, CARD_TAGS, type CardInput, type CardNode } from '../../../../../../aiworkspace/controls/cardRenderer.ts'

type Call = (props: unknown, state: State) => unknown
type State = { input: CardInput; created: Set<object>; steps: number; depth: number; deadline: number }
type Frame = { state: State; props: unknown; vars: Map<string, unknown> }
type Evaluate = (frame: Frame) => unknown
type Op = [string, string, ...unknown[]]

const next = Symbol()
const native = new Map([['Field', 'name'], ['Action', 'name'], ['Amount', 'prefix'], ['DefaultCard', '']])
const arity: Record<string, number> = {
  fn: 3, block: 1, if: 3, return: 1, const: 1, bind: 2, jsx: 3, attr: 2,
  literal: 1, id: 1, get: 2, call: 2, spread: 2, '!': 1, '?': 3, binary: 3,
}

function fail(at: string, reason: string): never {
  throw new Error(`render.jsx:${at} ${reason}`)
}

function instruction(raw: unknown, expected?: string): Op {
  if (!Array.isArray(raw) || typeof raw[0] !== 'string' || typeof raw[1] !== 'string' || !/^\d{1,5}:\d{1,5}$/.test(raw[1]) ||
    !Object.hasOwn(arity, raw[0]) || raw.length !== arity[raw[0]] + 2 || (expected && expected !== raw[0])) fail('1:1', 'Invalid instruction')
  return raw as Op
}

function list(value: unknown): unknown[] {
  if (!Array.isArray(value)) fail('1:1', 'Expected an instruction list')
  return value
}

function identifier(value: unknown, at: string): string {
  if (typeof value !== 'string' || !/^[$_\p{ID_Start}][$_\p{ID_Continue}]{0,127}$/u.test(value) ||
    ['__proto__', 'constructor', 'prototype'].includes(value)) fail(at, 'Invalid identifier')
  return value
}

function read(frame: Frame, obj: unknown, name: string, at: string) {
  if (!obj || typeof obj !== 'object' || (obj !== frame.state.input.row && obj !== frame.props)) fail(at, 'Only context and row properties are readable')
  return Object.hasOwn(obj, name) ? (obj as Record<string, unknown>)[name] : undefined
}

function bind(target: unknown, value: Evaluate, at: string): Evaluate {
  if (Array.isArray(target)) {
    if (target.length > 64) fail(at, 'Too many bindings')
    const names = target.map(name => identifier(name, at))
    return frame => {
      const obj = value(frame)
      for (const key of names) frame.vars.set(key, read(frame, obj, key, at))
      return next
    }
  }
  const name = identifier(target, at)
  return frame => { frame.vars.set(name, value(frame)); return next }
}

function cardNode(value: unknown, state: State, at: string): CardNode {
  if (typeof value === 'string' || typeof value === 'number') return String(value)
  if (value && typeof value === 'object' && state.created.has(value)) return value as CardNode
  fail(at, 'Expected a JSX element or text')
}

export function compileProgram(ops: unknown): (input: CardInput) => CardNode {
  let size = 0
  function check(value: unknown, depth: number) {
    size += typeof value === 'string' ? value.length + 2 : 4
    if (size > 196608 || depth > 96) fail('1:1', 'Program exceeds size or depth limit')
    if (Array.isArray(value)) for (const child of value) check(child, depth + 1)
    else if (value !== null && typeof value !== 'string' && typeof value !== 'boolean' && !Number.isFinite(value)) fail('1:1', 'Invalid operand')
  }
  check(ops, 0)
  const definitions = new Map<string, Op>()
  const calls = new Map<string, Call>()
  for (const raw of list(ops)) {
    const fn = instruction(raw, 'fn')
    const name = identifier(fn[2], fn[1])
    if (definitions.has(name) || native.has(name) || CARD_TAGS.includes(name)) fail(fn[1], 'Duplicate function name')
    definitions.set(name, fn)
  }
  const render = definitions.get('render')
  if (!render) fail('1:1', 'Missing function render(ctx)')

  function statement(raw: unknown): Evaluate {
    return bounded(instruction(raw), compileStatement)
  }

  function compileStatement([op, at, a, b, c]: Op): Evaluate {
    if (op === 'return') return expression(a)
    if (op === 'block') {
      const statements = list(a).map(statement)
      return frame => {
        const local = { ...frame, vars: new Map(frame.vars) }
        for (const run of statements) {
          const result = run(local)
          if (result !== next) return result
        }
        return next
      }
    }
    if (op === 'if') {
      const test = expression(a), yes = statement(b), no = c === null ? () => next : statement(c)
      return frame => test(frame) ? yes(frame) : no(frame)
    }
    if (op === 'const') {
      const declarations = list(a).map(raw => {
        const [, pos, target, value] = instruction(raw, 'bind')
        return bind(target, expression(value), pos)
      })
      return frame => { for (const assign of declarations) assign(frame); return next }
    }
    fail(at, 'Only const, if and return are allowed')
  }

  function jsx(at: string, tag: string, attrs: unknown[], children: unknown[]): Evaluate {
    const helper = definitions.has(tag)
    const allowed = native.get(tag) ?? 'className'
    if (!helper && !native.has(tag) && !CARD_TAGS.includes(tag)) fail(at, `Unknown tag ${tag}`)
    if (children.length && (native.has(tag) || helper || tag === 'br' || tag === 'hr')) fail(at, `${tag} cannot have children`)
    const names = new Set<string>()
    const props = attrs.map(raw => {
      const [, pos, key, value] = instruction(raw, 'attr')
      const name = identifier(key, pos)
      if (names.has(name) || (!helper && name !== allowed)) fail(pos, `Invalid attribute ${name}`)
      names.add(name)
      return { name, value: expression(value) }
    })
    if (!helper && allowed === 'name' && !props.length) fail(at, `${tag} needs a name`)
    const parts = children.map(expression)
    return frame => {
      const attrs: Record<string, unknown> = Object.create(null)
      for (const prop of props) attrs[prop.name] = prop.value(frame)
      if (helper) return calls.get(tag)!(attrs, frame.state)
      if (props.length && typeof attrs[allowed] !== 'string') fail(at, `${allowed} must be a string`)
      if (tag === 'Action' && !CARD_ACTIONS.includes(String(attrs.name))) fail(at, 'Unknown action')
      if (frame.state.created.size >= 128) fail(at, 'Too many elements')
      const element: Exclude<CardNode, string> = { tag, ...attrs }
      frame.state.created.add(element)
      for (const child of parts) {
        const value = child(frame)
        if (value != null && typeof value !== 'boolean') (element.children ??= []).push(cardNode(value, frame.state, at))
      }
      return element
    }
  }

  function compileExpression([op, at, a, b, c]: Op): Evaluate {
    if (op === 'jsx') return jsx(at, identifier(a, at), list(b), list(c))
    if (op === 'literal' && !Array.isArray(a)) return () => a
    if (op === 'id') {
      const name = identifier(a, at)
      return frame => {
        if (!frame.vars.has(name) && name !== 'undefined') fail(at, `Unknown name ${name}`)
        return frame.vars.get(name)
      }
    }
    if (op === 'get') {
      const base = expression(a), name = identifier(b, at)
      return frame => read(frame, base(frame), name, at)
    }
    if (op === 'call' || op === 'spread') {
      const name = identifier(a, at)
      if (!definitions.has(name)) fail(at, 'Only local functions can be called')
      const arg = b === null && op === 'call' ? () => undefined : expression(b)
      return frame => {
        const value = arg(frame)
        if (op === 'spread' && value !== frame.props) fail(at, 'Only the context can be spread')
        if (value && typeof value === 'object' && value !== frame.props && value !== frame.state.input.row) fail(at, 'Invalid helper argument')
        return calls.get(name)!(value, frame.state)
      }
    }
    if (op === '!') {
      const value = expression(a)
      return frame => !value(frame)
    }
    if (op === '?') {
      const test = expression(a), yes = expression(b), no = expression(c)
      return frame => test(frame) ? yes(frame) : no(frame)
    }
    if (op === 'binary') {
      const left = expression(b), right = expression(c)
      switch (a) {
        case '&&': return frame => left(frame) && right(frame)
        case '||': return frame => left(frame) || right(frame)
        case '??': return frame => left(frame) ?? right(frame)
        case '===': return frame => left(frame) === right(frame)
        case '!==': return frame => left(frame) !== right(frame)
        case '<': case '>': case '<=': case '>=': return frame => {
          const x = left(frame), y = right(frame)
          if (typeof x !== 'number' || typeof y !== 'number') fail(at, 'Expected numbers')
          return a === '<' ? x < y : a === '>' ? x > y : a === '<=' ? x <= y : x >= y
        }
      }
    }
    fail(at, 'Unsupported expression')
  }

  function expression(raw: unknown): Evaluate {
    return bounded(instruction(raw), compileExpression)
  }

  function bounded(node: Op, compile: (node: Op) => Evaluate): Evaluate {
    const run = compile(node)
    return frame => {
      const state = frame.state
      if (++state.steps > 4096 || (state.steps % 64 === 0 && performance.now() > state.deadline)) fail(node[1], 'Render budget exceeded')
      return run(frame)
    }
  }

  for (const [name, [, at, , param, body]] of definitions) {
    const setup = param === null ? undefined : bind(param, frame => frame.props, at)
    const run = statement(body)
    calls.set(name, (props, state) => {
      if (++state.depth > 12) fail(at, 'Too many nested calls')
      const local = { props, state, vars: new Map<string, unknown>() }
      setup?.(local)
      const result = run(local)
      if (result === next) fail(at, 'Missing return')
      state.depth--
      return result
    })
  }
  return input => {
    const state: State = { input, created: new Set(), steps: 0, depth: 0, deadline: performance.now() + 16 }
    return cardNode(calls.get('render')!(input, state), state, render[1])
  }
}
