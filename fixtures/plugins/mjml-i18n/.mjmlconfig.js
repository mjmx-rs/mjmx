// mjml-i18n's preprocessor, created with a locale and the template's variables.
const { createI18nPreprocessor } = require('@checkthiscloud/mjml-i18n')

module.exports = {
  packages: [],
  preprocessors: [
    createI18nPreprocessor({
      locale: 'cs',
      vars: {
        firstName: 'Ada',
        url: 'https://x.test/shop',
        vip: true,
        items: [{ name: 'Bread' }, { name: 'Milk' }],
      },
    }),
  ],
}
