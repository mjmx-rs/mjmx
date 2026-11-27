// mjmx plugin host: loads the components a .mjmlconfig lists and renders them on
// request from mjmx, over newline delimited JSON on stdin and stdout.
//
//   mjmx ── render ──────▶ host: new Component(...).render()
//        ◀── renderNode ──       a builtin child (renderChildren) or MJML text (renderMJML)
//        ── reply ───────▶
//        ◀── reply ──────
//
// Calls nest in both directions and form one stack, so a reply always answers the
// innermost request. Protocol I/O is synchronous (fs.readSync / fs.writeSync on fds 0
// and 1) because a plugin's render() is synchronous and blocks waiting for mjmx.

import fs from 'node:fs'
import path from 'node:path'
import { createRequire } from 'node:module'

const STDIN = 0
const STDOUT = 1
const EXIT_NO_MJML_CORE = 2
const EXIT_INVALID_PREPROCESSORS = 3
const CHUNK = 65536
const COMMENT_NODE = -1
const CHANGED_CHILDREN = 'children changed by a plugin are not supported'
const UNSUPPORTED_OPTIONS = 'renderMJML options are not supported'
const MEDIA_QUERY_WIDTH = 'a plugin media query needs a width'
const HEAD_RAW = 'head plugin render() output is not supported'

// Plugin output must never reach the protocol channel.
const stderrWrite = process.stderr.write.bind(process.stderr)
process.stdout.write = (chunk, ...rest) => stderrWrite(chunk, ...rest)
for (const level of ['log', 'info', 'debug']) {
  console[level] = (...args) => console.error(...args)
}

const scratch = new Int32Array(new SharedArrayBuffer(4))
const sleep = (ms) => Atomics.wait(scratch, 0, 0, ms)

function send(message) {
  const bytes = Buffer.from(JSON.stringify(message) + '\n')
  let offset = 0
  while (offset < bytes.length) {
    try {
      offset += fs.writeSync(STDOUT, bytes, offset)
    } catch (error) {
      if (error.code !== 'EAGAIN') throw error
      sleep(1)
    }
  }
}

let pending = ''
const chunk = Buffer.alloc(CHUNK)

function readLine() {
  for (;;) {
    const newline = pending.indexOf('\n')
    if (newline >= 0) {
      const line = pending.slice(0, newline)
      pending = pending.slice(newline + 1)
      return line
    }
    let read
    try {
      read = fs.readSync(STDIN, chunk, 0, CHUNK, null)
    } catch (error) {
      if (error.code === 'EAGAIN') {
        sleep(1)
        continue
      }
      throw error
    }
    if (read === 0) process.exit(0)
    pending += chunk.toString('utf8', 0, read)
  }
}

function packageVersion(requireFrom, name) {
  let dir = path.dirname(requireFrom.resolve(name))
  while (dir !== path.dirname(dir)) {
    const manifest = path.join(dir, 'package.json')
    if (fs.existsSync(manifest)) {
      const json = JSON.parse(fs.readFileSync(manifest, 'utf8'))
      if (json.name === name) return json.version
    }
    dir = path.dirname(dir)
  }
  return 'unknown'
}

function readConfig(configPath, requireFrom) {
  if (configPath.endsWith('.js')) return requireFrom(configPath)
  return JSON.parse(fs.readFileSync(configPath, 'utf8'))
}

// mjml's registerCustomComponent: a class, or an array or object walked recursively,
// so Babel modules (`{ default: Class }`) nested in an array load too. The module's
// own default export is taken first, as handleMjmlConfigComponents does.
function componentClasses(value) {
  if (typeof value === 'function') return [value]
  if (!value || typeof value !== 'object') return []
  return Object.keys(value).flatMap((key) => componentClasses(value[key]))
}

function moduleClasses(module) {
  return componentClasses(module && module.default ? module.default : module)
}

function tagName(klass) {
  return typeof klass.getTagName === 'function' ? klass.getTagName() : klass.componentName
}

function isHeadComponent(klass) {
  for (let proto = klass; proto; proto = Object.getPrototypeOf(proto)) {
    if (proto.name === 'HeadComponent') return true
  }
  return false
}

// An addMediaQuery spec as strings, so mjml's `NaN` stays `NaN`; mjmx builds the rule.
// The plugin context sets no gutter, so mjml's gutter `padding` never appears.
function mediaQuerySpec({ parsedWidth, unit } = {}) {
  if (parsedWidth == null || unit == null) throw new Error(MEDIA_QUERY_WIDTH)
  return { width: String(parsedWidth), unit: String(unit) }
}

// mjml-core's minifyOutlookConditionnals (sic), which mjml runs over the whole document:
// whitespace between tags inside `<!--[if ...]>` blocks goes. mjmx's own components
// already emit compact conditionals, so only plugin markup needs it.
function loadConditionalMinifier(requireFrom) {
  try {
    const helper = requireFrom('mjml-core/lib/helpers/minifyOutlookConditionnals')
    return helper.default || helper
  } catch {
    return (content) =>
      content.replace(/(<!--\[if\s[^\]]+]>)([\s\S]*?)(<!\[endif]-->)/gm, (match, prefix, body, suffix) => {
        const processed = body
          .replace(/(^|>)(\s+)(<|$)/gm, (m, before, space, after) => `${before}${after}`)
          .replace(/\s{2,}/gm, ' ')
        return `${prefix}${processed}${suffix}`
      })
  }
}

function evaluate(style, breakpoint) {
  return typeof style === 'function' ? String(style(breakpoint)) : String(style)
}

// Plain JSON with object keys sorted, so two values compare by content.
function canonical(value) {
  if (Array.isArray(value)) return value.map(canonical)
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.keys(value).sort().map((key) => [key, canonical(value[key])]))
  }
  return value
}

const same = (a, b) => JSON.stringify(canonical(a)) === JSON.stringify(canonical(b))

// mjml-parser-xml's convertBooleans (on by default): attribute values "true" and
// "false" become booleans on every parsed element.
function convertBooleans(attrs) {
  const out = {}
  for (const [name, value] of Object.entries(attrs || {})) {
    out[name] = value === 'true' ? true : value === 'false' ? false : value
  }
  return out
}

function withBooleans(node) {
  return {
    ...node,
    attributes: convertBooleans(node.attributes),
    globalAttributes: convertBooleans(node.globalAttributes),
    rawAttrs: convertBooleans(node.rawAttrs),
    children: (node.children || []).map(withBooleans),
  }
}

// Every child node mjmx sent in the current document render, by $id.
const sentNodes = new Map()
let renderDepth = 0

function remember(nodes) {
  for (const node of nodes || []) {
    if (node.$id !== COMMENT_NODE) sentNodes.set(node.$id, node)
    remember(node.children)
  }
}

let nextId = 1
let dispatch = () => {}

// Send a request to mjmx and wait for its reply, serving any request mjmx makes in
// the meantime.
function call(kind, body) {
  const id = nextId++
  send({ id, kind, ...body })
  for (;;) {
    const message = JSON.parse(readLine())
    if (message.re === id) {
      if (message.err) throw new Error(message.err.message)
      return message.ok
    }
    dispatch(message)
  }
}

// A builtin as a plugin container's child: mjmx renders it. The class extends mjml's
// own, so statics such as isRawElement() and defaultAttributes stay mjml's; head styles
// are cleared because mjmx's render registers them.
function proxyClass(Base, name) {
  return class extends Base {
    static componentName = name

    constructor(initialDatas = {}) {
      super(initialDatas)
      this.initialDatas = initialDatas
      for (const key of ['headStyle', 'componentHeadStyle']) {
        Object.defineProperty(this, key, { value: undefined, writable: true, configurable: true })
      }
    }

    render() {
      const { $id, attributes, content, children } = this.initialDatas
      if ($id === COMMENT_NODE) return content
      const sent = sentNodes.get($id)
      if (
        !sent ||
        !same(attributes || {}, sent.attributes) ||
        (content || '') !== sent.content ||
        !same(children || [], sent.children)
      ) {
        throw new Error(CHANGED_CHILDREN)
      }
      const containerWidth = String(this.context.containerWidth)
      const { nonRawSiblings } = this.props
      const props = typeof nonRawSiblings === 'number' ? { props: { nonRawSiblings } } : {}
      return call('renderNode', { node: $id, ...props, context: { containerWidth } }).html
    }
  }
}

// jsonToXML reads `attributes` on every node, which a hand built node may lack.
function withAttributes(node) {
  return {
    ...node,
    attributes: node.attributes || {},
    children: (node.children || []).map(withAttributes),
  }
}

function renderFragment(mjml, tag, containerWidth) {
  return call('renderNode', { mjml, tagName: tag, context: { containerWidth: String(containerWidth) } }).html
}

// mjml's renderMJML parses MJML text and renders it with mjml's components; here mjmx
// does both. Patched on each mjml-core copy's Component.prototype (the deepest owner
// of renderMJML), never on a plugin class that overrides it.
const patched = new WeakSet()

function patchRenderMjml(klass) {
  let owner = null
  for (let proto = klass.prototype; proto; proto = Object.getPrototypeOf(proto)) {
    if (Object.prototype.hasOwnProperty.call(proto, 'renderMJML')) owner = proto
  }
  if (!owner || patched.has(owner)) return
  patched.add(owner)
  owner.renderMJML = function renderMJML(mjml, options = {}) {
    if (options && Object.keys(options).length > 0) throw new Error(UNSUPPORTED_OPTIONS)
    if (typeof mjml !== 'string') return this.context.processing(mjml, this.context)
    return renderFragment(mjml, tagName(this.constructor), this.context.containerWidth)
  }
}

function buildComponents(core, builtins, classes) {
  const components = {}
  for (const name of builtins) {
    components[name] = proxyClass(core.components[name] || core.BodyComponent, name)
  }
  for (const [name, klass] of classes) components[name] = klass
  return components
}

// mjml-group's getElementWidth: the cell width for a group child. With a `%` width it
// divides by the group's containerWidth string, so mjml writes `NaNpx`; kept as is.
function elementWidth(state, width, parent, groupWidth) {
  if (!width) return `${parseInt(parent.width, 10) / parseInt(parent.siblings, 10)}px`
  const { unit, parsedWidth } = state.widthParser(width, { parseFloatToInt: false })
  if (unit === '%') return `${(100 * parsedWidth) / groupWidth}px`
  return `${parsedWidth}${unit}`
}

// The cell a layout parent writes around a plugin child, from mjml-section,
// mjml-group and mjml-wrapper's renderers: built from the child's own attributes and
// styles, plus what the parent supplies.
function layoutCell(state, component, parent, groupWidth, html) {
  const align = component.getAttribute('align')
  const outlookClass = state.suffixCssClasses(component.getAttribute('css-class'), 'outlook')
  switch (parent.kind) {
    case 'section': {
      const attrs = component.htmlAttributes({ align, class: outlookClass, style: 'tdOutlook' })
      return `<!--[if mso | IE]><td ${attrs} ><![endif]-->${html}<!--[if mso | IE]></td><![endif]-->`
    }
    case 'wrapper': {
      const attrs = component.htmlAttributes({ align, class: outlookClass, width: parent.width })
      return `<!--[if mso | IE]><tr><td ${attrs} ><![endif]-->${html}<!--[if mso | IE]></td></tr><![endif]-->`
    }
    case 'group': {
      const width = component.getWidthAsPixel
        ? component.getWidthAsPixel()
        : component.getAttribute('width')
      const attrs = component.htmlAttributes({
        style: {
          align,
          'vertical-align': component.getAttribute('vertical-align'),
          width: elementWidth(state, width, parent, groupWidth),
        },
      })
      return `<!--[if mso | IE]><td ${attrs} ><![endif]-->${html}<!--[if mso | IE]></td><![endif]-->`
    }
    default:
      throw new Error(`unknown layout parent: ${parent.kind}`)
  }
}

// mjml's `globalData.classes`, values converted as mjml-parser-xml converts them.
function classesWithBooleans(classes) {
  return Object.fromEntries(Object.entries(classes || {}).map(([name, attrs]) => [name, convertBooleans(attrs)]))
}

// Run the head plugins in order, as mjml's mj-head handlerChildren does. A failure
// carries the index of the node that threw.
function runHead(state, { nodes, globalData }) {
  const context = {
    globalData: { breakpoint: globalData.breakpoint, classes: classesWithBooleans(globalData.classes) },
    components: state.components,
    add: (attr) => {
      throw new Error(`head plugin add('${attr}') is not supported`)
    },
  }
  nodes.forEach((sent, index) => {
    try {
      const node = withBooleans(sent)
      const Component = state.classes.get(node.tagName)
      const component = new Component({
        attributes: node.attributes,
        globalAttributes: {},
        rawAttrs: {},
        content: node.content,
        children: node.children,
        context,
        props: {},
      })
      if (typeof component.handler === 'function') component.handler()
      if (typeof component.render === 'function' && String(component.render() || '') !== '') {
        throw new Error(HEAD_RAW)
      }
    } catch (error) {
      error.headIndex = index
      throw error
    }
  })
  return {}
}

function render(state, { node: sent, context: ctx, breakpoint, props, parent, globalData }) {
  const node = withBooleans(sent)
  // mjml-group merges this under each child's own attributes.
  const attributes =
    parent && parent.kind === 'group' ? { mobileWidth: 'mobileWidth', ...node.attributes } : node.attributes
  const Component = state.classes.get(node.tagName)
  const headStyles = new Map()
  const componentStyles = []
  const mediaQueries = {}
  const context = {
    containerWidth: ctx.containerWidth,
    globalData: { breakpoint, classes: classesWithBooleans(globalData && globalData.classes) },
    components: state.components,
    addHeadStyle: (name, style) => headStyles.set(name, style),
    addComponentHeadSyle: (style) => componentStyles.push(style),
    addMediaQuery: (className, spec) => {
      mediaQueries[className] = mediaQuerySpec(spec)
    },
    processing: (child, childContext) =>
      renderFragment(
        state.jsonToXML(withAttributes(child)),
        node.tagName,
        (childContext || context).containerWidth,
      ),
  }
  if (renderDepth === 0) sentNodes.clear()
  remember(node.children)
  renderDepth++
  try {
    const component = new Component({
      attributes,
      globalAttributes: node.globalAttributes,
      rawAttrs: node.rawAttrs,
      content: node.content,
      children: node.children,
      context,
      props: props || {},
    })
    // What mjml's initComponent registers on construction.
    if (component.headStyle) context.addHeadStyle(node.tagName, component.headStyle)
    if (component.componentHeadStyle) context.addComponentHeadSyle(component.componentHeadStyle)
    const rendered = String(component.render())
    const html = state.minifyConditionals(
      parent ? layoutCell(state, component, parent, ctx.containerWidth, rendered) : rendered,
    )

    const headStyle = {}
    for (const [name, style] of headStyles) headStyle[name] = evaluate(style, breakpoint)
    return {
      html,
      head: {
        headStyle,
        componentsHeadStyle: componentStyles.map((style) => evaluate(style, breakpoint)),
        mediaQueries,
      },
    }
  } finally {
    renderDepth--
  }
}

function reply(message, produce) {
  try {
    send({ re: message.id, ok: produce() })
  } catch (error) {
    const err = { message: String(error && error.message), stack: error && error.stack }
    if (error && typeof error.headIndex === 'number') err.index = error.headIndex
    send({ re: message.id, err })
  }
}

// The config's preprocessors as functions to run, mjml's `flow(preprocessors)` input:
// an array or a single function. With them off, any listed are ignored with a note,
// as mjml never reads them without `mjmlConfigPath`.
function loadPreprocessors(config, configPath, { runPreprocessors: run, quiet }) {
  const listed = config.preprocessors
  const entries = Array.isArray(listed) ? listed : listed == null ? [] : [listed]
  if (!run) {
    if (entries.length > 0 && !quiet) {
      process.stderr.write(`mjmx: preprocessors in ${configPath} run only with --config, as in mjml\n`)
    }
    return []
  }
  if (!entries.every((entry) => typeof entry === 'function')) {
    process.stderr.write(
      `mjmx plugin host: preprocessors in ${configPath} must be functions; write them in a .mjmlconfig.js\n`,
    )
    process.exit(EXIT_INVALID_PREPROCESSORS)
  }
  return entries
}

function preprocess(preprocessors, { source }) {
  let text = source
  for (const run of preprocessors) {
    text = run(text)
    if (typeof text !== 'string') throw new Error(`a preprocessor returned ${typeof text}, not a string`)
  }
  return { source: text }
}

function main() {
  // Run as `node --input-type=module --eval <script> <config> <options>`: there is no
  // script path in argv, so the config and the options JSON are the last two.
  const configPath = path.resolve(process.argv[process.argv.length - 2])
  const options = JSON.parse(process.argv[process.argv.length - 1])
  const configDir = path.dirname(configPath)
  const requireFrom = createRequire(path.join(configDir, 'noop.js'))

  try {
    requireFrom.resolve('mjml-core')
  } catch {
    process.stderr.write(`mjmx plugin host: mjml-core not found from ${configDir}; run \`npm i mjml\`\n`)
    process.exit(EXIT_NO_MJML_CORE)
  }
  try {
    requireFrom('mjml')
  } catch {
    // mjml is optional; mjml-core alone is enough for leaf plugins.
  }
  const core = requireFrom('mjml-core')
  const minifyConditionals = loadConditionalMinifier(requireFrom)

  const config = readConfig(configPath, requireFrom)
  const packages = Array.isArray(config.packages) ? config.packages : []
  const preprocessors = loadPreprocessors(config, configPath, options)
  const classes = new Map()
  const tags = []
  const dependencies = {}
  for (const entry of packages) {
    const resolved = entry.startsWith('.') || path.isAbsolute(entry)
      ? path.resolve(configDir, entry)
      : requireFrom.resolve(entry)
    for (const klass of moduleClasses(requireFrom(resolved))) {
      const name = tagName(klass)
      classes.set(name, klass)
      patchRenderMjml(klass)
      Object.assign(dependencies, klass.dependencies || {})
      tags.push({
        name,
        kind: isHeadComponent(klass) ? 'head' : 'body',
        endingTag: Boolean(klass.endingTag),
        rawElement: Boolean(klass.rawElement),
        allowedAttributes: klass.allowedAttributes || {},
        defaultAttributes: klass.defaultAttributes || {},
      })
    }
  }

  send({
    id: 0,
    kind: 'hello',
    mjmlCore: packageVersion(requireFrom, 'mjml-core'),
    tags,
    dependencies,
    packageCount: packages.length,
    preprocessorCount: preprocessors.length,
    hasOptions: Boolean(config.options),
  })

  const jsonToXML = requireFrom('mjml-core/lib/helpers/jsonToXML')
  const widthParser = requireFrom('mjml-core/lib/helpers/widthParser')
  const state = {
    classes,
    components: {},
    minifyConditionals,
    jsonToXML: jsonToXML.default || jsonToXML,
    widthParser: widthParser.default || widthParser,
    suffixCssClasses: core.suffixCssClasses,
  }
  dispatch = (message) => {
    switch (message.kind) {
      case 'shutdown':
        process.exit(0)
      case 'init':
        return reply(message, () => {
          state.components = buildComponents(core, message.builtins || [], classes)
          return {}
        })
      case 'render':
        return reply(message, () => render(state, message))
      case 'head':
        return reply(message, () => runHead(state, message))
      case 'preprocess':
        return reply(message, () => preprocess(preprocessors, message))
      default:
        return send({ re: message.id, err: { message: `unknown request kind: ${message.kind}` } })
    }
  }
  for (;;) dispatch(JSON.parse(readLine()))
}

main()
