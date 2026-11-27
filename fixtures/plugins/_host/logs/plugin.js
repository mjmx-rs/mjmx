// Writes to stdout through console.log; the host must keep it off the protocol.
const { BodyComponent } = require('mjml-core')

class MjLogs extends BodyComponent {
  static componentName = 'mj-logs'
  static endingTag = true

  render() {
    console.log('noise')
    return '<p>ok</p>'
  }
}

module.exports = MjLogs
