// A container that wraps its children, and a leaf to nest inside them, so mjmx and
// the host call each other in both directions.
const { BodyComponent } = require('mjml-core')

class MjWrapbox extends BodyComponent {
  static componentName = 'mj-wrapbox'

  render() {
    return `<div class="wb">${this.renderChildren()}</div>`
  }
}

class MjPill extends BodyComponent {
  static componentName = 'mj-pill'

  render() {
    return '<i>pill</i>'
  }
}

module.exports = { MjWrapbox, MjPill }
