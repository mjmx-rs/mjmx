// Two preprocessors, applied in order: the second sees the first one's output.
module.exports = {
  packages: [],
  preprocessors: [
    (xml) => xml.replace(/@@x@@/g, 'X1'),
    (xml) => xml.replace(/X1/g, 'X12'),
  ],
}
