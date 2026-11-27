// Plugins under mj-section, mj-group and mj-wrapper, for every branch of the cell
// those parents write around a child.
const { BodyComponent } = require('mjml-core')
const MjColumn = require('mjml-column').default || require('mjml-column')

// A column subclass: the group cell takes its width from getWidthAsPixel, and the
// column registers a media query.
class MjCellcol extends MjColumn {
  static componentName = 'mj-cellcol'
}

// A container with its own Outlook cell style and align, echoing its props.
class MjCell extends BodyComponent {
  static componentName = 'mj-cell'
  static allowedAttributes = { align: 'string', width: 'string', 'css-class': 'string' }
  static defaultAttributes = { align: 'right' }

  getStyles() {
    return { tdOutlook: { 'vertical-align': 'top', width: '200px' } }
  }

  render() {
    const { index, sibling, first, last } = this.props
    const props = `${index}/${sibling}/${first}/${last}/${this.getAttribute('mobileWidth')}`
    return `<div class="cell" data-props="${props}">${this.renderChildren()}</div>`
  }
}

// A plain container, for body level cases (mjmx sends no props there yet).
class MjHold extends BodyComponent {
  static componentName = 'mj-hold'

  render() {
    return `<div class="hold">${this.renderChildren()}</div>`
  }
}

// Builds its child column by hand, so the column gets no nonRawSiblings.
class MjNprops extends BodyComponent {
  static componentName = 'mj-nprops'

  render() {
    const [child] = this.props.children
    const Column = this.context.components[child.tagName]
    return new Column({ ...child, context: this.context, props: {} }).render()
  }
}

module.exports = [MjCell, MjCellcol, MjHold, MjNprops]
