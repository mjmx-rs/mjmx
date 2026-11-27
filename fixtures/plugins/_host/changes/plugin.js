// A container that changes its children's attributes, which mjmx refuses.
const { BodyComponent } = require('mjml-core')

class MjChg extends BodyComponent {
  static componentName = 'mj-chg'

  render() {
    return this.renderChildren(this.props.children, { attributes: { x: '1' } })
  }
}

module.exports = MjChg
