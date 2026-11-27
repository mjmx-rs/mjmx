// Head plugins beside a body tag: a handler that stores a value the body tag reads
// later, and two that use parts of the head API mjmx does not support.
const { BodyComponent, HeadComponent } = require('mjml-core')

let label = 'unset'

class MjHeadThing extends HeadComponent {
  static componentName = 'mj-head-thing'
  static allowedAttributes = { label: 'string' }

  handler() {
    label = this.getAttribute('label')
  }
}

class MjHeadAdd extends HeadComponent {
  static componentName = 'mj-head-add'

  handler() {
    this.context.add('style', 'x')
  }
}

class MjHeadRaw extends HeadComponent {
  static componentName = 'mj-head-raw'

  handler() {}

  render() {
    return '<style>x</style>'
  }
}

class MjOk extends BodyComponent {
  static componentName = 'mj-ok'
  static endingTag = true

  render() {
    return `<p>ok ${label}</p>`
  }
}

module.exports = [MjHeadThing, MjHeadAdd, MjHeadRaw, MjOk]
