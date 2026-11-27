const { BodyComponent } = require('mjml-core')

class MjThrows extends BodyComponent {
  static componentName = 'mj-throws'
  static endingTag = true

  render() {
    throw new Error('boom')
  }
}

module.exports = MjThrows
