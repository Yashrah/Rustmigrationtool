const pricing = require("./pricing");

exports.total = (req, res) => {
  const { price, quantity } = req.body;
  res.json({ total: pricing.total(price, quantity).toFixed(2) });
};

exports.parse = (req, res) => {
  // biome-ignore lint/suspicious/noDoubleEquals: the analyzer has to flag this
  if (req.params.text == "") {
    throw new TypeError("empty");
  }
  res.json({ quantity: pricing.parseQuantity(req.params.text) });
};
