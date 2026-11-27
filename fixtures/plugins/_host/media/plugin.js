// Media queries from plugins: one with a width, one without.
const { BodyComponent } = require('mjml-core')

class MjMedia extends BodyComponent {
  static componentName = 'mj-media'
  static endingTag = true

  render() {
    this.context.addMediaQuery('mj-x-50', { parsedWidth: 50, unit: '%' })
    return '<p>ok</p>'
  }
}

class MjMediaEmpty extends BodyComponent {
  static componentName = 'mj-media-empty'
  static endingTag = true

  render() {
    this.context.addMediaQuery('y', {})
    return '<p>empty</p>'
  }
}

module.exports = [MjMedia, MjMediaEmpty]
