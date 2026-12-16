import ts from 'typescript'
import { MAX_CARD_SOURCE } from '../../../../../../aiworkspace/controls/cardRenderer.ts'
import { compileProgram } from './cardRuntime.ts'

export function buildProgram(source: string): unknown {
  if (typeof source !== 'string' || source.length > MAX_CARD_SOURCE) throw new Error('render.jsx:1:1 Invalid source size')
  let file: ts.SourceFile
  try {
    file = ts.createSourceFile('render.jsx', source, ts.ScriptTarget.Latest, false, ts.ScriptKind.JSX)
  } catch {
    throw new Error('render.jsx:1:1 Invalid or deeply nested JSX')
  }
  function location(at: ts.Node | number) {
    const pos = file.getLineAndCharacterOfPosition(typeof at === 'number' ? at : at.getStart(file))
    return `${pos.line + 1}:${pos.character + 1}`
  }
  function fail(at: ts.Node | number, reason: string): never {
    throw new Error(`render.jsx:${location(at)} ${reason}`)
  }
  const [error] = (file as ts.SourceFile & { parseDiagnostics: readonly ts.Diagnostic[] }).parseDiagnostics
  if (error) fail(error.start ?? 0, ts.flattenDiagnosticMessageText(error.messageText, ' '))
  function checkDepth(node: ts.Node, depth: number) {
    if (depth > 64) fail(node, 'JSX is too deeply nested')
    ts.forEachChild(node, child => checkDepth(child, depth + 1))
  }
  checkDepth(file, 0)

  function binding(name: ts.BindingName) {
    if (ts.isIdentifier(name)) return name.text
    if (!ts.isObjectBindingPattern(name)) fail(name, 'Expected a name or { row, isChild, … }')
    return name.elements.map(item => {
      if (!ts.isIdentifier(item.name) || item.propertyName || item.initializer || item.dotDotDotToken) fail(item, 'Expected a simple name')
      return item.name.text
    })
  }

  function statement(node: ts.Statement): unknown {
    const at = location(node)
    if (ts.isReturnStatement(node) && node.expression) return ['return', at, expression(node.expression)]
    if (ts.isBlock(node)) return ['block', at, node.statements.map(statement)]
    if (ts.isIfStatement(node)) return ['if', at, expression(node.expression), statement(node.thenStatement), node.elseStatement ? statement(node.elseStatement) : null]
    if (ts.isVariableStatement(node) && node.declarationList.flags & ts.NodeFlags.Const) {
      return ['const', at, node.declarationList.declarations.map(item => {
        if (!item.initializer) fail(item, 'Missing const value')
        return ['bind', location(item), binding(item.name), expression(item.initializer)]
      })]
    }
    fail(node, 'Only const, if and return are allowed')
  }

  function expression(node: ts.Expression | ts.JsxChild): unknown {
    const at = location(node)
    if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node)) {
      const head = ts.isJsxElement(node) ? node.openingElement : node
      if (!ts.isIdentifier(head.tagName)) fail(head, 'Expected a tag name')
      const tag = head.tagName.text
      const attrs = head.attributes.properties
      const children = ts.isJsxElement(node) ? node.children.filter(child =>
        !(ts.isJsxText(child) && !child.text.trim() && /[\r\n]/.test(child.text)) &&
        !(ts.isJsxExpression(child) && !child.expression)) : []
      if (!children.length && attrs.length === 1 && ts.isJsxSpreadAttribute(attrs[0])) {
        return ['spread', at, tag, expression(attrs[0].expression)]
      }
      const props = attrs.map(attr => {
        if (!ts.isJsxAttribute(attr) || !ts.isIdentifier(attr.name) || !attr.initializer) fail(attr, 'Expected name={value}')
        return ['attr', location(attr), attr.name.text, expression(attr.initializer)]
      })
      return ['jsx', at, tag, props, children.map(expression)]
    }
    if (ts.isJsxText(node)) {
      const text = /[\r\n]/.test(node.text) ? node.text.split(/\r?\n/).map(s => s.trim()).filter(Boolean).join(' ') : node.text
      return ['literal', at, text]
    }
    if (ts.isJsxExpression(node) && node.expression && !node.dotDotDotToken) return expression(node.expression)
    if (ts.isParenthesizedExpression(node)) return expression(node.expression)
    if (ts.isStringLiteralLike(node)) return ['literal', at, node.text]
    if (ts.isNumericLiteral(node)) return ['literal', at, Number(node.text)]
    if (node.kind === ts.SyntaxKind.TrueKeyword || node.kind === ts.SyntaxKind.FalseKeyword) return ['literal', at, node.kind === ts.SyntaxKind.TrueKeyword]
    if (node.kind === ts.SyntaxKind.NullKeyword) return ['literal', at, null]
    if (ts.isIdentifier(node)) return ['id', at, node.text]
    if (ts.isPropertyAccessExpression(node) && !node.questionDotToken) return ['get', at, expression(node.expression), node.name.text]
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && !node.questionDotToken && node.arguments.length <= 1) {
      return ['call', at, node.expression.text, node.arguments.length ? expression(node.arguments[0]) : null]
    }
    if (ts.isPrefixUnaryExpression(node) && node.operator === ts.SyntaxKind.ExclamationToken) return ['!', at, expression(node.operand)]
    if (ts.isConditionalExpression(node)) return ['?', at, expression(node.condition), expression(node.whenTrue), expression(node.whenFalse)]
    if (ts.isBinaryExpression(node)) return ['binary', at, node.operatorToken.getText(file), expression(node.left), expression(node.right)]
    fail(node, 'Unsupported expression')
  }

  return file.statements.map(fn => {
    if (!ts.isFunctionDeclaration(fn) || !fn.name || !fn.body || fn.asteriskToken || fn.parameters.length > 1 ||
      fn.modifiers?.some(mod => mod.kind !== ts.SyntaxKind.ExportKeyword && mod.kind !== ts.SyntaxKind.DefaultKeyword)) {
      fail(fn, 'Expected function render(ctx) or a helper function')
    }
    const param = fn.parameters[0]
    if (param?.initializer || param?.dotDotDotToken) fail(param, 'Expected a context parameter')
    return ['fn', location(fn), fn.name.text, param ? binding(param.name) : null, statement(fn.body)]
  })
}

export function compileCard(source: string) {
  return compileProgram(buildProgram(source))
}
