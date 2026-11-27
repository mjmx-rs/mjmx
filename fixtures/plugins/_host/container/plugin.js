// A non ending tag that holds element children but never renders them.
const { BodyComponent } = require('mjml-core')

class MjBox extends BodyComponent {
  static componentName = 'mj-box'

  render() {
    return '<div>box</div>'
  }
}

module.exports = MjBox
