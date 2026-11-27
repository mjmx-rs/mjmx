// A preprocessor that turns a marker tag into a real one, so lint sees the result.
module.exports = {
  packages: [],
  preprocessors: [(xml) => xml.replace(/<mj-x-marker \/>/g, '<mj-text>marked</mj-text>')],
}
