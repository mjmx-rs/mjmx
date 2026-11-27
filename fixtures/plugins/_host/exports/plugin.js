// Classes nested the way Babel compiled packages export them: an array of
// `{ __esModule, default }` modules, as mjml-bullet-list does.
const { BodyComponent } = require('mjml-core')

class MjDeep extends BodyComponent {
  static componentName = 'mj-deep'

  render() {
    return '<p>deep</p>'
  }
}

module.exports = [{ __esModule: true, default: MjDeep }]
