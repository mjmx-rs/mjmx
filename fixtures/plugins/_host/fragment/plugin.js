// Plugins that return renderMJML fragments, one per path mjmx handles.
const { BodyComponent } = require('mjml-core')

function fragment(name, mjml, extra = {}) {
  return class extends BodyComponent {
    static componentName = name
    static endingTag = Boolean(extra.endingTag)

    render() {
      return typeof mjml === 'function' ? mjml.call(this) : this.renderMJML(mjml, extra.options)
    }
  }
}

function container(name, open, close) {
  return class extends BodyComponent {
    static componentName = name

    render() {
      return `${open}${this.renderChildren()}${close}`
    }
  }
}

class MjFragBoom extends BodyComponent {
  static componentName = 'mj-frag-boom'

  render() {
    throw new Error('boom from a fragment')
  }
}

module.exports = [
  fragment('mj-frag-text', function text() {
    return this.renderMJML(`<mj-text>${this.getContent()}</mj-text>`)
  }, { endingTag: true }),
  fragment('mj-frag-obj', function obj() {
    return this.renderMJML({ tagName: 'mj-text', content: 'obj' })
  }),
  fragment('mj-frag-ctx', function ctx() {
    return this.context.processing(
      { tagName: 'mj-image', attributes: { src: 'https://x.test/i.png' } },
      { ...this.context, containerWidth: '200px' },
    )
  }),
  fragment('mj-frag-nest', '<mj-frag-text>in</mj-frag-text>'),
  fragment('mj-frag-box', '<mj-frag-wrap><mj-text>boxed</mj-text></mj-frag-wrap>'),
  container('mj-frag-wrap', '<div class="fw">', '</div>'),
  container('mj-wrapbox-frag', '<div class="wbf">', '</div>'),
  fragment('mj-frag-throw', '<mj-frag-boom />'),
  MjFragBoom,
  fragment('mj-frag-self', '<mj-frag-self />'),
  fragment('mj-frag-group', '<mj-group></mj-group>'),
  fragment('mj-frag-column', '<mj-column><mj-text>a</mj-text></mj-column>'),
  fragment('mj-frag-column-wide', '<mj-column width="50%"><mj-text>b</mj-text></mj-column>'),
  fragment('mj-frag-bad', '<mj-text>'),
  fragment('mj-frag-unknown', '<mj-nope />'),
  fragment('mj-frag-opts', '<mj-text>x</mj-text>', { options: { keepComments: false } }),
  fragment(
    'mj-frag-comment',
    '<!-- c --><mj-section><mj-include path="x.mjml" /><mj-column><mj-text>t</mj-text></mj-column></mj-section>',
  ),
  fragment('mj-frag-img', '<mj-image src="https://x.test/i.png" />'),
]
