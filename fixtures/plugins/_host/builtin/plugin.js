// Claims a builtin tag name; mjmx refuses to start.
const { BodyComponent } = require('mjml-core')

class MjText extends BodyComponent {
  static componentName = 'mj-text'

  render() {
    return '<p>x</p>'
  }
}

module.exports = MjText
