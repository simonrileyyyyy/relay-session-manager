#!/usr/bin/env node
// Draws build/icon.png (1024px): a lime diamond with a relay notch on a near-black tile.
// Then run `npm run generate-icons` to make icon.ico / icon.icns from it.
const fs = require('fs');
const path = require('path');
const { createCanvas } = require('@napi-rs/canvas');

const S = 1024, out = path.join(__dirname, '..', 'build', 'icon.png');
const c = createCanvas(S, S), x = c.getContext('2d');
const r = S * 0.22;
x.beginPath();
x.moveTo(r, 0); x.lineTo(S - r, 0); x.quadraticCurveTo(S, 0, S, r);
x.lineTo(S, S - r); x.quadraticCurveTo(S, S, S - r, S);
x.lineTo(r, S); x.quadraticCurveTo(0, S, 0, S - r);
x.lineTo(0, r); x.quadraticCurveTo(0, 0, r, 0); x.closePath();
const g = x.createLinearGradient(0, 0, 0, S);
g.addColorStop(0, '#16171b'); g.addColorStop(1, '#0b0c0e');
x.fillStyle = g; x.fill();
x.strokeStyle = 'rgba(255,255,255,0.08)'; x.lineWidth = S * 0.006; x.stroke();

const diamond = (cx, cy, h, fill) => { x.beginPath(); x.moveTo(cx, cy - h); x.lineTo(cx + h, cy); x.lineTo(cx, cy + h); x.lineTo(cx - h, cy); x.closePath(); x.fillStyle = fill; x.fill(); };
diamond(S * 0.5, S * 0.5, S * 0.27, '#b4f02a');   // main diamond
diamond(S * 0.5, S * 0.5, S * 0.105, '#0b0c0e');  // hollow centre
diamond(S * 0.5, S * 0.5, S * 0.045, '#b4f02a');  // core dot

fs.writeFileSync(out, c.toBuffer('image/png'));
console.log('wrote ' + out);
