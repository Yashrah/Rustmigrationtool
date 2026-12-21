const express = require("express");
const { total, parse } = require("./handlers");

const app = express();

async function health(_req, res) {
  console.log("health check at", Date.now());
  res.json({ ok: true });
}

app.get("/health", health);
app.post("/total", total);
app.get("/parse/:text", parse);

module.exports = { app, health };
