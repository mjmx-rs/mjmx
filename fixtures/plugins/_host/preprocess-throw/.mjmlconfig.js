// A preprocessor that throws on a marker, and one that returns a non string.
module.exports = {
  packages: [],
  preprocessors: [
    (xml) => {
      if (xml.includes('@@throw@@')) throw new Error('boom from a preprocessor')
      return xml
    },
    (xml) => (xml.includes('@@undefined@@') ? undefined : xml),
  ],
}
