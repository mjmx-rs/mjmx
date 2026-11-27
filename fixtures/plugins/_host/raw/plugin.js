// A raw element plugin; refused until containers arrive.
const { BodyComponent } = require('mjml-core')

class MjRawish extends BodyComponent {
  static componentName = 'mj-rawish'
  static rawElement = true

  render() {
    return '<p>x</p>'
  }
}

module.exports = MjRawish
