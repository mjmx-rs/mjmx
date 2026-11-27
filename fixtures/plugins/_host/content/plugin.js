// Echo what a plugin receives: text content on a non ending tag, and an attribute's type.
const { BodyComponent } = require('mjml-core')

class MjEcho extends BodyComponent {
  static componentName = 'mj-echo'

  render() {
    return `<p>[${this.getContent()}]</p>`
  }
}

class MjFlag extends BodyComponent {
  static componentName = 'mj-flag'
  static allowedAttributes = { on: 'boolean' }

  render() {
    return `<p>${typeof this.getAttribute('on')}</p>`
  }
}

module.exports = [MjEcho, MjFlag]
