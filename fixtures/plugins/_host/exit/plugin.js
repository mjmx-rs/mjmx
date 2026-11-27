// A plugin that ends the host process, so the session dies; and one that keeps working.
const { BodyComponent } = require('mjml-core')

class MjExit extends BodyComponent {
  static componentName = 'mj-exit'
  static endingTag = true

  render() {
    process.exit(1)
  }
}

class MjAlive extends BodyComponent {
  static componentName = 'mj-alive'
  static endingTag = true

  render() {
    return '<p>alive</p>'
  }
}

module.exports = [MjExit, MjAlive]
