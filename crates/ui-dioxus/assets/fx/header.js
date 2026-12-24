// Kubetaro, the header of the Overview: a ring of 420 thin blades, pearl on one side and brushed steel on the other.
// Only a picture: it knows nothing of the cluster and tells nothing. It reads `data-shown` on #header-fx and `data-light` on .app, and draws
// in a canvas of its own in that layer. If it cannot, the band stays plain.
// A picture is the mean of many passes. Each one moves the pixel grid, the lamps and the lens a little, so edges, shadows and blur are
// sampled, not filtered: that keeps the moire precise. At rest the passes add up, then nothing is drawn any more.
(function () {
  'use strict';
  const ONCE = Symbol.for('kubetaro.header'); if (document[ONCE]) return; document[ONCE] = true;

  const N = 420, NPHI = 96, TAU = Math.PI * 2;
  const PASSES = 160, READY = 32; // a finished picture, and one that may replace another without a visible step
  const ENTER = 1.12, FADE = 260; // the entrance in s, from one light to the other in ms
  const REBUILD = 120;            // ms between two sizes while the window is dragged
  const SLOW = 8, HOPELESS = 60;  // ms for a pass: above, only a still picture; above, none
  // One unit is one CSS px at the distance of the object, in a band of 230 px
  const RADIUS = 330, WALL = 9, THICK = 1.05, FLOOR = -108, MIDDLE = 60; // the ring, a blade, the floor, the x of the middle
  const SWIRL = .42;              // how far the blades are turned from the radius: it brings the moire to the front left
  const GAP = RADIUS * Math.sin(TAU / N) * Math.cos(SWIRL); // between two blades
  const EDGE = 366.03;            // from the middle of the ring to its left edge, as it is seen
  const DIST = 900, UP = .43, CENTRE = 86, ZOOM = .95, LENS = 2.4, FOCUS = DIST * .80;
  const POOL = 640, SOFT = 96;    // the table of the soft shade under the ring: half its side, its cells

  // ---- shaders
  const glsl = x => x.toFixed(5);
  const HEAD = `#version 300 es
precision highp float; precision highp int; precision highp sampler2D;
`;
  const COMMON = HEAD + `const int N=${N}, NPHI=${NPHI}; const float TAU=6.2831853, THICK=${glsl(THICK)}, GAP=${glsl(GAP)}, FLOOR=${glsl(FLOOR)};
uniform sampler2D uShape, uBlade; uniform mat4 uVP; uniform vec3 uEye, uLamp, uSpot, uMask; uniform float uNight;
struct Blade { vec3 c; float s; vec3 u, n; float tone; }; // centre, size, direction of its plane, normal
Blade blade(int i){ vec4 a=texelFetch(uBlade,ivec2(i,0),0), b=texelFetch(uBlade,ivec2(i,1),0); return Blade(a.xyz,a.w,vec3(b.x,0.,b.y),vec3(b.y,0.,-b.x),b.z); }
`;
  const BLADE_VS = COMMON + `
layout(location=0) in vec4 aV; // angle step, 0 outer 1 inner, side -1 or 1, 0 face 1 cut
uniform float uProject; out vec3 vP; flat out int vI; out vec2 vK; out float vPhi;
void main(){
  int i=gl_InstanceID; Blade b=blade(i); int k=int(aV.x); vec2 R=texelFetch(uShape,ivec2(k==NPHI?0:k,i),0).rg;
  float r=(aV.y<.5?R.x:R.y)*b.s, f=aV.x*TAU/float(NPHI); vec3 p=b.c+r*(cos(f)*b.u+vec3(0.,sin(f),0.))+b.n*aV.z*THICK*.5;
  // the stripes on the floor are the same blades, thrown there from the spot above
  if(uProject>.5) p+=(p-uSpot)*(p.y-FLOOR)/(uSpot.y-p.y);
  vP=p; vI=i; vK=vec2(aV.z,aV.w>.5?1.+aV.y:0.); vPhi=f; gl_Position=b.s<.03?vec4(2.,2.,2.,1.):uVP*vec4(p,1.);
}`;
  const BLADE_FS = COMMON + `
in vec3 vP; flat in int vI; in vec2 vK; in float vPhi; out vec4 o;
vec2 shape(int i,float f){ float x=mod(f/TAU*float(NPHI),float(NPHI)); int k=int(x);
  return mix(texelFetch(uShape,ivec2(k%NPHI,i),0).rg,texelFetch(uShape,ivec2((k+1)%NPHI,i),0).rg,fract(x)); }
// how deep a point of the plane of blade i is inside its outline (negative: outside)
float depth(int i,Blade b,vec3 q){ vec2 e=vec2(dot(q,b.u),q.y); float r=length(e); vec2 R=shape(i,atan(e.y,e.x))*b.s; return min(R.x-r,r-R.y); }
// from blade to blade along a ray: 1 when nothing is met
float walk(vec3 P,vec3 L,int i){
  float open=1., d0=dot(L,blade(i).n); int st=d0>0.?1:-1; if(abs(d0)<1e-4) return 1.;
  for(int k=1;k<=14;k++){
    int j=(i+k*st+N)%N; Blade b=blade(j); float den=dot(L,b.n); if(abs(den)<1e-4) break;
    float t=dot(b.c-P,b.n)/den; if(t<0.) continue; vec3 q=P+L*t-b.c; if(q.y>150.||t>520.) break;
    open*=1.-smoothstep(-.9,.9,depth(j,b,q)); if(open<.02) break; }
  return open; }
// a soft box in the direction c, with its width along x
float box(vec3 d,vec3 c,vec3 x,vec2 h,vec2 soft){ float t=dot(d,c); if(t<=.02) return 0.; vec3 y=cross(c,x);
  vec2 p=abs(vec2(dot(d,x),dot(d,y))/t)-h, a=1.-smoothstep(-soft,soft,p); return a.x*a.y; }
const vec3 TOP=vec3(-.0499,.7985,-.5989), LEFT=vec3(-.8597,.2599,.4398), RIGHT=vec3(.7994,.1599,-.5795);
// the studio: a large box above and behind, a tall window at the left, a thin strip at the right
vec3 studio(vec3 d,float rough,float strip){ float y=d.y*.5+.5, k=mix(1.,.86,uNight); vec2 s=vec2(.10+rough,.08+rough);
  vec3 g=mix(mix(vec3(.055,.115,.135),vec3(.56,.64,.66),smoothstep(.15,.9,y)),mix(vec3(.004,.010,.014),vec3(.022,.042,.052),smoothstep(.2,1.,y)),uNight);
  g+=k*vec3(1.55,1.62,1.62)*box(d,TOP,vec3(1.,0.,0.),vec2(1.10,.34),s);
  g+=k*vec3(.42,.52,.55)*box(d,LEFT,vec3(.455,0.,.890),vec2(.40,.62),s);
  g+=k*strip*vec3(.80,.95,.98)*box(d,RIGHT,vec3(.587,0.,.810),vec2(.12,.9),s); return g; }
// the same studio, seen by a matt surface
vec3 wrap(vec3 n){ float y=n.y*.5+.5, k=mix(1.,.86,uNight);
  vec3 g=mix(mix(vec3(.05,.105,.125),vec3(.46,.53,.55),smoothstep(.08,.98,y)),mix(vec3(.006,.013,.017),vec3(.022,.040,.049),y),uNight);
  g+=k*vec3(.50,.52,.52)*pow(max(dot(n,TOP)*.6+.4,0.),2.); g+=k*vec3(.13,.155,.165)*pow(max(dot(n,LEFT)*.6+.4,0.),2.); return g; }
// mother of pearl: a faint swing between green and blue, never warm (a warm colour means a failure in this app)
vec3 film(float c){ return vec3(.90,1.06,1.07)+vec3(.02,.05,.12)*cos(TAU*(vec3(.0,.2,.5)+c)); }
void main(){
  Blade b=blade(vI); vec3 V=normalize(uEye-vP), L=normalize(uLamp-vP), q=vP-b.c, lamp=mix(vec3(1.95,2.,1.98),vec3(1.35,1.42,1.42),uNight), col;
  if(vK.y<.5){ // a face: pearl on one side, brushed steel on the other
    vec3 n=b.n*sign(vK.x); bool pearl=n.x>0.; int j=(vI+(vK.x>0.?1:-1)+N)%N; Blade c=blade(j);
    // what light comes in between two blades, and what they send to each other
    float dn=depth(j,c,vP-c.c), ao=.5*(1.-dn/sqrt(dn*dn+GAP*GAP)), open=ao/(1.-.62*(1.-ao));
    float nl=max(dot(n,L),0.), vis=nl>0.?walk(vP,L,vI):0., nv=max(dot(n,V),0.), fr=pow(1.-nv,5.);
    vec3 R=reflect(-V,n), amb=wrap(normalize(n*.4+normalize(vec3(0.,q.y,dot(q,b.u))+1e-3)))*open, key=lamp*nl*vis*3.2;
    vec3 other=(pearl?vec3(.045,.115,.135):vec3(.40,.45,.455))*wrap(vec3(0.,.3,1.))*.7, e=mix(other,studio(R,.16,pearl?1.-uNight:1./* its edge on the pearl looks like a stain at night */),walk(vP,R,vI));
    if(pearl) col=vec3(.86,.885,.88)*mix(vec3(.945,1.015,.985),vec3(.935,.995,1.03),.5+.5*cos(TAU*(nv*1.3+q.y*.003)))*(amb+key)+(.05+.60*fr)*e*mix(vec3(1.),film(nv*1.6+q.y*.0022),.5);
    else col=vec3(.055,.10,.115)*(amb+key)+mix(vec3(.35,.475,.51),vec3(1.),fr)*(e*mix(open,1.,.35)+key*.25);
  } else { // the cut: polished, a little round, it carries the light of the whole volume
    bool inner=vK.y>1.5; vec2 A=shape(vI,vPhi-.02), B=shape(vI,vPhi+.02);
    vec2 t=normalize((inner?B.y:B.x)*vec2(cos(vPhi+.02),sin(vPhi+.02))-(inner?A.y:A.x)*vec2(cos(vPhi-.02),sin(vPhi-.02))+1e-5), m=vec2(t.y,-t.x)*(inner?-1.:1.);
    vec3 n=normalize(m.x*b.u+vec3(0.,m.y,0.)+b.n*vK.x*.55); float nl=max(dot(n,L),0.), vis=nl>0.?walk(vP+n*.2,L,vI):0., nv=max(dot(n,V),0.), fr=pow(1.-nv,5.);
    col=vec3(.80,.83,.83)*(wrap(n)*(inner?.34:.86)+lamp*nl*vis*.75)+(.09+.55*fr)*studio(reflect(-V,n),.10,1.)*(inner?.4:1.)*mix(vec3(1.),film(nv*.9),.35);
    col*=mix(mix(vec3(.55,.66,.70),vec3(1.),smoothstep(.0,.62,nv)),vec3(1.),uNight); // by day the far edge would melt into the pale ground
  }
  float a=smoothstep(uMask.x,uMask.y,gl_FragCoord.x); o=vec4(col*b.tone*a,a);
}`;
  // only what the spot and the ring do to the floor is drawn: light, or a cool shade
  const floor = lit => COMMON + `uniform sampler2D uSoft; uniform float uShown; in vec3 vP; out vec4 o;
void main(){
  vec2 q=vec2(vP.x-${glsl(MIDDLE)},vP.z); float a=texture(uSoft,q/${glsl(POOL)}*.5+.5).r*uShown, pool=exp(-pow(length(q)/490.,4.))*uShown, m=smoothstep(uMask.x,uMask.z,gl_FragCoord.x);
  float lit=${glsl(lit)}, dark=1.-(1.-a*mix(.62,.75,uNight))*(1.-(1.-lit)*pool*mix(.50,.66,uNight)); vec3 glow=mix(vec3(.05),vec3(.030,.052,.061),uNight)*lit*pool*(1.-a);
  o=vec4(mix(vec3(.030,.062,.075),vec3(.001,.003,.004),uNight)*dark*m+glow*m,dark*m);
}`;
  const FLOOR_VS = COMMON + `out vec3 vP;
void main(){ vec2 c=vec2(gl_VertexID&1,gl_VertexID>>1)*2.-1.; vP=vec3(c.x*2600.,FLOOR,c.y*1300.-300.); gl_Position=uVP*vec4(vP,1.); }`;
  const FULL_VS = HEAD + `void main(){ gl_Position=vec4(vec2(gl_VertexID&1,gl_VertexID>>1)*4.-1.,0.,1.); }`;
  const COPY_FS = HEAD + `uniform sampler2D uT; out vec4 o; void main(){ o=texelFetch(uT,ivec2(gl_FragCoord.xy),0); }`;
  // from the mean to the screen, over the picture before (uMix)
  const SHOW_FS = HEAD + `uniform sampler2D uT, uOld; uniform float uExp, uMix; out vec4 o;
vec3 tone(vec3 x){ x*=uExp; return clamp((x*(2.51*x+.03))/(x*(2.43*x+.59)+.14),0.,1.); }
void main(){
  ivec2 p=ivec2(gl_FragCoord.xy); vec4 c=texelFetch(uT,p,0);
  vec3 k=c.a>1e-4?tone(c.rgb/max(c.a,.02)):vec3(0.); k=mix(12.92*k,1.055*pow(max(k,1e-5),vec3(1./2.4))-.055,step(.0031308,k));
  float n=(fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715))))-.5)/255.; // half a level of still grain: no steps in the soft shades
  o=clamp(vec4(k*c.a+n,c.a+n),0.,1.); if(uMix<1.) o=mix(texelFetch(uOld,p,0),o,uMix); }`;

  // ---- the ring
  const clamp = x => Math.min(1, Math.max(0, x));
  const ease = (a, b, x) => { x = clamp((x - a) / (b - a)); return x * x * (3 - 2 * x) };
  // the section of the tube is an oval that turns on itself along the ring, once, so that it closes
  const oval = f => Math.pow(Math.pow(Math.abs(Math.cos(f) / 98), 2.3) + Math.pow(Math.abs(Math.sin(f) / 52), 2.3), -1 / 2.3);
  let ring = null;
  function makeRing() {
    const shape = new Float32Array(N * NPHI * 2), at = [], balls = [], soft = new Uint8Array(SOFT * SOFT), h2 = FLOOR * FLOOR;
    for (let i = 0; i < N; i++) {
      const w = i / N * TAU, fat = 1 + .12 * Math.cos(w + 1.2), grain = Math.sin(i * 12.9898) * 43758.5453; let r2 = 0;
      for (let k = 0; k < NPHI; k++) { const o = (i * NPHI + k) * 2, r = fat * oval(k / NPHI * TAU - .4 - w); shape[o] = r; shape[o + 1] = r - WALL; r2 += r * r / NPHI }
      const p = { x: RADIUS * Math.cos(w) + MIDDLE, z: -RADIUS * Math.sin(w), turn: Math.atan2(Math.cos(w), -Math.sin(w)) + SWIRL, tone: .965 + (grain - Math.floor(grain)) * .07 };
      at.push(p); if (i % 6 === 3) balls.push([p.x - MIDDLE, p.z, r2 * h2 * .43]);
    }
    // the shade under the ring is smooth: a small table is enough, and one ball for six blades
    const cell = i => ((i + .5) / SOFT * 2 - 1) * POOL;
    for (let i = 0; i < soft.length; i++) {
      const x = cell(i % SOFT), z = cell(Math.floor(i / SOFT)); let a = 0;
      for (const [bx, bz, r] of balls) a += r / ((x - bx) ** 2 + (z - bz) ** 2 + h2) ** 2;
      soft[i] = 255 * (1 - Math.exp(-a));
    }
    return { shape, at, soft };
  }

  // ---- what the context holds
  const canvas = document.createElement('canvas'), style = o => Object.assign(canvas.style, o);
  style({ position: 'absolute', top: 0, right: 0, pointerEvents: 'none', visibility: 'hidden' });
  let gl = null;
  let G = null;     // programs and tables, as long as the context lives
  let T = null;     // the targets of a picture in the making, given back at rest
  let still = null; // the last picture that was finished, or stopped, in 8 bits
  let V = null;     // the view of that picture: size, light, where each blade is seen

  function open() {
    gl = canvas.getContext('webgl2', { antialias: false, depth: false, failIfMajorPerformanceCaveat: true });
    if (!gl) return false;
    const info = gl.getExtension('WEBGL_debug_renderer_info'); // a processor in the place of the GPU would work for seconds
    return !/swiftshader|llvmpipe|soft|basic render/i.test(gl.getParameter(info ? info.UNMASKED_RENDERER_WEBGL : gl.RENDERER));
  }
  const bind = (i, t) => { gl.activeTexture(gl.TEXTURE0 + i); gl.bindTexture(gl.TEXTURE_2D, t) };
  const into = f => { gl.bindFramebuffer(gl.FRAMEBUFFER, f); gl.viewport(0, 0, V.w, V.h); gl.disable(gl.BLEND) };
  function texture(inside, w, h, format, type, data, filter) {
    const t = gl.createTexture(); bind(0, t); gl.texImage2D(gl.TEXTURE_2D, 0, inside, w, h, 0, format, type, data);
    for (const k of ['MIN_FILTER', 'MAG_FILTER', 'WRAP_S', 'WRAP_T']) gl.texParameteri(gl.TEXTURE_2D, gl['TEXTURE_' + k], k[0] === 'W' ? gl.CLAMP_TO_EDGE : filter || gl.NEAREST);
    return t;
  }
  function target(inside, type) {
    const t = texture(inside, V.w, V.h, gl.RGBA, type, null), f = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, f); gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
    return { t, f, w: V.w, h: V.h };
  }
  function drop(x) { if (x) { gl.deleteFramebuffer(x.f); gl.deleteTexture(x.t) } }
  function dropTargets() { if (T) { drop(T.sum); drop(T.one); gl.deleteRenderbuffer(T.depth); T = null } }
  const fits = x => !!x && x.w === V.w && x.h === V.h;
  function targets() {
    if (T && fits(T.sum)) return; dropTargets();
    // no multisampling: on tile GPUs it costs far more than a few more passes
    T = { sum: target(gl.RGBA16F, gl.HALF_FLOAT), one: target(gl.RGBA16F, gl.HALF_FLOAT), depth: gl.createRenderbuffer() };
    gl.bindRenderbuffer(gl.RENDERBUFFER, T.depth); gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, V.w, V.h);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, T.depth);
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE && !gl.isContextLost()) throw new Error('no target');
  }

  function tools() {
    if (!gl.getExtension('EXT_color_buffer_float')) return null; ring = ring || makeRing();
    const program = (vs, fs) => {
      const p = gl.createProgram();
      for (const [type, source] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
        const s = gl.createShader(type); gl.shaderSource(s, source); gl.compileShader(s); gl.attachShader(p, s); gl.deleteShader(s);
      }
      gl.linkProgram(p); return { p, u: {} };
    };
    const g = { blade: program(BLADE_VS, BLADE_FS), shade: program(BLADE_VS, floor(0)), floor: program(FLOOR_VS, floor(1)), copy: program(FULL_VS, COPY_FS), show: program(FULL_VS, SHOW_FS) };
    g.programs = Object.values(g); g.beside = gl.getExtension('KHR_parallel_shader_compile'); g.fence = null; g.ready = false;
    // one blade: two faces, the outer cut, the inner cut. It is drawn 420 times, each with its own outline
    const v = [], ix = [];
    for (const [cut, sa, ra, sb, rb] of [[0, -1, 0, -1, 1], [0, 1, 1, 1, 0], [1, -1, 0, 1, 0], [1, 1, 1, -1, 1]]) {
      const at = v.length / 4;
      for (let k = 0; k <= NPHI; k++) v.push(k, ra, sa, cut, k, rb, sb, cut);
      for (let k = 0; k < NPHI; k++) { const a = at + k * 2; ix.push(a, a + 1, a + 2, a + 2, a + 1, a + 3) }
    }
    g.count = ix.length; g.vao = gl.createVertexArray(); g.bare = gl.createVertexArray(); gl.bindVertexArray(g.vao);
    const buffer = (kind, data) => { gl.bindBuffer(kind, gl.createBuffer()); gl.bufferData(kind, data, gl.STATIC_DRAW) };
    buffer(gl.ARRAY_BUFFER, new Int16Array(v)); buffer(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array(ix)); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 4, gl.SHORT, false, 0, 0);
    g.shape = texture(gl.RG32F, NPHI, N, gl.RG, gl.FLOAT, ring.shape); g.table = new Float32Array(N * 8); g.blades = texture(gl.RGBA32F, N, 2, gl.RGBA, gl.FLOAT, null);
    g.soft = texture(gl.R8, SOFT, SOFT, gl.RED, gl.UNSIGNED_BYTE, ring.soft, gl.LINEAR);
    return g;
  }
  const UNIFORMS = 'uShape uBlade uSoft uVP uEye uLamp uSpot uMask uNight uShown uProject uT uOld uMix uExp'.split(' ');
  function linked({ p, u }) {
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) return false; for (const n of UNIFORMS) u[n] = gl.getUniformLocation(p, n); return true;
  }

  // ---- the camera
  const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  // (jx, jy): a place in the pixel, (lx, ly): a place on the lens
  function camera(v, jx, jy, lx, ly) {
    const yaw = look[0] * .075, up = UP + look[1] * .030, sa = Math.sin(yaw), ca = Math.cos(yaw), su = Math.sin(up), cu = Math.cos(up);
    const x = [ca, 0, -sa], y = [-sa * su, cu, -ca * su], z = [sa * cu, su, ca * cu], eye = z.map((e, i) => e * DIST + x[i] * lx + y[i] * ly);
    const n = 60, f = 6000, b = 2 * DIST / 230 * ZOOM, a = b * v.H / v.w * v.dpr, far = -(f + n) / (f - n), at = -dot(z, eye);
    // the lens moves, the plane of focus stays
    const cx = 1 - 2 * (v.middle * v.dpr - v.x0) / v.w - a * lx / FOCUS - 2 * jx / v.w, cy = 2 * CENTRE / 230 - 1 - b * ly / FOCUS - 2 * jy / v.h, m = [];
    for (let i = 0; i < 3; i++) m.push(a * x[i] + cx * z[i], b * y[i] + cy * z[i], far * z[i], -z[i]);
    m.push(cx * at - a * dot(x, eye), cy * at - b * dot(y, eye), far * at - 2 * f * n / (f - n), -at); return { m, eye };
  }
  // The view for the size of the band. The left edge of the ring stands right of the title, and only that part has pixels
  function view({ W, H, dpr, clear, night }) {
    const x0 = Math.floor((clear - 4) * dpr), middle = clear + 48 + Math.max(0, W - clear - 640) * .72 + EDGE * H / 230;
    const v = { W, H, dpr, clear, night, x0, w: Math.round(W * dpr) - x0, h: Math.round(H * dpr), middle }, lean = look; look = [0, 0];
    const { m, eye } = camera(v, 0, 0, 0, 0); look = lean;
    v.seen = ring.at.map(p => { // in CSS px of the band
      const q = r => m[r] * p.x + m[8 + r] * p.z + m[12 + r], w = q(3); return [((q(0) / w * .5 + .5) * v.w + x0) / dpr, (.5 - q(1) / w * .5) * H];
    });
    // the turn that shows each blade by its edge: under the pointer the shutter opens
    v.open = ring.at.map(p => {
      let d = Math.atan2(eye[0] - p.x, eye[2] - p.z) - p.turn; d -= Math.PI * Math.round(d / Math.PI);
      return .45 * Math.tanh(d / .45) * ease(1.45, .8, Math.abs(d));
    });
    return v;
  }

  // ---- the picture
  let pass = 0;   // how many are in the mean
  let shown = 1;  // how much of the floor is there yet
  // The blades now. At the entrance they grow from the middle of the tube and turn into place, from the right to the title
  function pose(t) {
    const d = G.table; shown = ease(.05, .95, t);
    for (let i = 0; i < N; i++) {
      const p = ring.at[i], late = clamp(1 - (V.seen[i][0] - V.clear) / 760), g = 1 - Math.pow(1 - clamp((t - late * .42) / .70), 3), a = p.turn + turn[i] + (1 - g) * .9;
      d.set([p.x, 0, p.z, g], i * 4); d.set([Math.sin(a), Math.cos(a), p.tone, 0], (N + i) * 4);
    }
    bind(1, G.blades); gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, N, 2, gl.RGBA, gl.FLOAT, d);
  }
  function halton(i, b) { let f = 1, r = 0; while (i > 0) { f /= b; r += f * (i % b); i = Math.floor(i / b) } return r }
  // at density 1 the tightest blades are as fine as the pixels: a wider, softer pixel keeps a false grain away
  const tent = u => u < .5 ? Math.sqrt(2 * u) - 1 : 1 - Math.sqrt(2 - 2 * u);
  function drawPass(k) {
    const h = b => halton(k + 1, b), at = b => V.dpr < 1.5 ? tent(h(b)) : h(b) - .5, r = Math.sqrt(h(5)) * LENS, f = h(7) * TAU, D = V.dpr, cam = camera(V, at(2), at(3), r * Math.cos(f), r * Math.sin(f));
    // the lamp: a large box behind, above and to the left. The spot: so high over the middle that its light passes between the blades
    const p = h(11), q = h(13), lamp = [-950 + p * 900, 1750 + q * 300, -1450 + q * 700], w = Math.sqrt(q) * 42, spot = [MIDDLE + w * Math.cos(p * TAU), 14000, w * Math.sin(p * TAU)];
    const use = ({ p, u }, project) => {
      gl.useProgram(p); gl.uniform1i(u.uShape, 0); gl.uniform1i(u.uBlade, 1); gl.uniform1i(u.uSoft, 2); gl.uniform1f(u.uProject, project);
      gl.uniformMatrix4fv(u.uVP, false, cam.m); gl.uniform3fv(u.uEye, cam.eye); gl.uniform3fv(u.uLamp, lamp); gl.uniform3fv(u.uSpot, spot);
      gl.uniform1f(u.uNight, +V.night); gl.uniform1f(u.uShown, shown); gl.uniform3f(u.uMask, 8 * D, 34 * D, 178 * D);
    };
    into(T.one.f); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT); bind(0, G.shape); bind(1, G.blades); bind(2, G.soft);
    gl.disable(gl.DEPTH_TEST); use(G.floor, 0); gl.bindVertexArray(G.bare); gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    use(G.shade, 1); gl.bindVertexArray(G.vao); gl.drawElementsInstanced(gl.TRIANGLES, G.count, gl.UNSIGNED_SHORT, 0, N);
    gl.enable(gl.DEPTH_TEST); use(G.blade, 0); gl.drawElementsInstanced(gl.TRIANGLES, G.count, gl.UNSIGNED_SHORT, 0, N);
  }
  function full({ p, u }, t, set) { // one program over the whole target
    gl.disable(gl.DEPTH_TEST); gl.useProgram(p); bind(0, t); gl.uniform1i(u.uT, 0); if (set) set(u);
    gl.bindVertexArray(G.bare); gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
  // n more passes in the mean. In a moving frame with few of them the last frames help: a short trail, no crawling edges
  function add(n, trail) {
    for (targets(); n > 0; n--) {
      drawPass(trail ? pass % 8 : pass); pass++;
      into(T.sum.f); gl.enable(gl.BLEND); gl.blendColor(0, 0, 0, 1 / (trail ? Math.min(6, pass) : pass)); gl.blendFunc(gl.CONSTANT_ALPHA, gl.ONE_MINUS_CONSTANT_ALPHA);
      full(G.copy, T.one.t);
    }
  }
  let part = 1; // how much of the picture in the making is in sight, over the one before
  function develop(to) {
    into(to); const old = fits(still) ? still.t : null;
    full(G.show, T.sum.t, u => { bind(1, old || T.sum.t); gl.uniform1i(u.uOld, 1); gl.uniform1f(u.uMix, old ? part : 1); gl.uniform1f(u.uExp, V.night ? 1 : .92) });
  }
  function fit() { // right before a drawing, for a new size empties the canvas. It hangs on the right edge, where the ring is cut
    if (canvas.width !== V.w || canvas.height !== V.h) { canvas.width = V.w; canvas.height = V.h }
    style({ width: V.w / V.dpr + 'px', height: V.h / V.dpr + 'px', visibility: 'visible' });
  }
  const paint = () => { fit(); develop(null) };
  function paintStill() { fit(); into(null); full(G.copy, still.t) }
  function freeze() { const s = target(gl.RGBA8, gl.UNSIGNED_BYTE); develop(s.f); drop(still); still = s; part = 1 } // keeps what is in sight

  // ---- the movement
  const turn = new Float32Array(N), speed = new Float32Array(N), goal = new Float32Array(N);
  let look = [0, 0], drift = [0, 0], want = [0, 0], mouse = [0, 0], inside = false, live = false, bent = false; // bent: not in its place of rest
  // Each blade is tied to its neighbours: a push runs along the ring and dies out. True while something moves
  function swing(dt) {
    const n = Math.max(1, Math.ceil(dt * 240)), h = dt / n; let busy = 0;
    // right of blade 312 the shutter opens by half only and looks ruffled: the open zone stops there
    const x = Math.min(mouse[0], V.seen[312][0]);
    for (let i = 0; i < N; i++) {
      const d = (V.seen[i][0] - x) / 125, e = (Math.min(V.seen[i][1], V.H * .8) - mouse[1]) / 130; goal[i] = inside ? V.open[i] * Math.exp(-d * d - e * e) : 0;
    }
    for (let k = 0; k < n; k++) {
      for (let i = 0; i < N; i++) {
        const l = (i + N - 1) % N, r = (i + 1) % N, e = turn[i] - goal[i];
        speed[i] += h * (12000 * (turn[l] - goal[l] + turn[r] - goal[r] - 2 * e) - 60 * e - 10 * speed[i]);
      }
      for (let i = 0; i < N; i++) turn[i] += h * speed[i];
      for (let i = 0; i < 2; i++) { drift[i] += h * (60 * (want[i] - look[i]) - 15.5 * drift[i]); look[i] += h * drift[i] }
    }
    for (let i = 0; i < N; i++) busy = Math.max(busy, Math.abs(speed[i]) * 3, Math.abs(turn[i] - goal[i]) * 3);
    for (let i = 0; i < 2; i++) busy = Math.max(busy, Math.abs(drift[i]), Math.abs(want[i] - look[i]));
    return busy > .008;
  }
  function settle() { turn.fill(0); speed.fill(0); look = [0, 0]; drift = [0, 0]; want = [0, 0]; inside = live = bent = false; enter = 0 }

  // ---- the course of a picture
  const calmer = matchMedia('(prefers-reduced-motion: reduce)');
  const band = { left: 0, top: 0, W: 0, H: 0, dpr: 0, clear: 0, night: false }; // as it is now. V is the one of the picture
  let awake = false, dead = false, done = false; // in sight; given up; finished and on the canvas
  let raf = 0, last = 0, built = 0, hold = 0;    // hold: passes before the new picture takes the place of the old one
  let stirred = false, enter = 0, entered = false, fade = 0; // the entrance, once, and the change of light: 0 no, -1 at the next frame, else its start
  let cost = 0, few = 0, tired = false, late = -1, quick = 1; // ms for a pass, passes in a frame, a machine too slow to move
  const calm = () => tired || calmer.matches, enough = () => tired ? READY : PASSES;
  const resized = () => V.W !== band.W || V.H !== band.H || V.dpr !== band.dpr;
  const wake = () => { if (!raf && awake) raf = requestAnimationFrame(step) };
  const stop = () => { cancelAnimationFrame(raf); raf = 0; awake = false };

  // The driver compiles, then finishes its work at the first pass, unseen. The page does not wait: the app is still opening
  function warm() {
    if (G.fence) return gl.getSyncParameter(G.fence, gl.SYNC_STATUS) === gl.SIGNALED;
    if (G.beside && !G.programs.every(x => gl.getProgramParameter(x.p, G.beside.COMPLETION_STATUS_KHR))) return false;
    if (!G.programs.every(linked)) { if (!gl.isContextLost()) giveUp(); return false }
    build(0); pose(9); add(1); G.fence = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0); gl.flush(); return false;
  }
  function start(now) {
    if (!cost) measure(); if (cost > HOPELESS) return giveUp();
    G.ready = true; if (!entered && !calm()) enter = -1; entered = true; build(now); wake();
  }
  function measure() { // what a pass costs, by waiting for it
    const one = new Float32Array(4), run = n => { const t = performance.now(); add(n); gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.FLOAT, one); return (performance.now() - t) / n };
    run(2); cost = Math.max(.2, Math.min(run(4), run(4))); few = Math.min(V.dpr < 1.5 ? 14 : 8, Math.max(1, Math.floor(16 / cost))); tired = cost > SLOW;
  }
  // Late frames, but for the first ones: fewer passes, then no movement. A slow screen (30 Hz to save power) is not a slow machine
  function tooSlow(dt) {
    quick = Math.min(quick, Math.max(dt, .004)); late = late * .9 + (dt > Math.max(.021, quick * 1.5) ? .1 : 0);
    if (late < .55) return false; late = 0; if (few <= 2) return true; few = Math.max(2, Math.floor(few * .7)); return false;
  }
  function build(now) { V = view(band); built = now; pass = 0; stirred = false; hold = calm() ? enough() : READY; fade = 0; part = 1; done = false }
  function atOnce() { // the picture before the page is painted: few passes, the others follow. A slow machine takes its time
    const n = Math.min(READY, Math.floor(45 / cost)); build(performance.now()); if (n < 12) return; pose(9); add(n); paint(); if (!calm()) hold = 0;
  }
  function over(night) { // from what is in sight to the next picture
    if (!done && pass) freeze(); V.night = night; pass = 0; hold = 0; fade = -1; part = 0; done = false;
  }
  function frame(now) {
    raf = 0; if (!awake || !G || gl.isContextLost()) return;
    if (!G.ready) return warm() ? start(now) : wake();
    const dt = Math.min(.05, Math.max(0, (now - last) / 1000)); last = now;
    if (resized() && now - built >= REBUILD) build(now);
    if ((enter > 0 || live) && tooSlow(dt)) { tired = true; settle(); over(V.night) }
    if (enter < 0) enter = now; if (fade < 0) fade = now;
    const t = enter ? (now - enter) / 1000 : 9; if (t >= ENTER) enter = 0;
    if (live) { bent = true; live = swing(dt) }
    const moving = !!enter || live, trail = few < 4; if (!moving && bent && !inside) settle();
    if (moving) { done = false; if (!trail || !stirred) pass = 0; pose(t); add(few, trail) }
    else if (!done) { if (stirred && trail) pass = 0; if (stirred || !pass) pose(9); add(Math.min(few, enough() - pass)) }
    stirred = moving;
    if (fade) { part = ease(0, FADE, now - fade); if (part >= 1) fade = 0 }
    if (moving || !done && pass >= hold) paint();
    if (!moving && !fade && !done && pass >= enough()) { freeze(); dropTargets(); done = true }
    if (moving || !done || resized()) wake();
  }
  const safe = f => e => { try { f(e) } catch (_) { giveUp() } }, step = safe(frame);
  function sleep() { stop(); if (V && (!done || bent)) { settle(); done = false; dropTargets() } } // no frame, and nothing half made is kept
  function giveUp() {
    dead = true; stop(); for (const o of [tree, marks, sizes]) o.disconnect(); canvas.remove(); dropTargets(); drop(still); canvas.width = canvas.height = 1; G = T = V = still = gl = null;
  }

  // ---- what the page says
  function sync() {
    if (dead) return; const on = !!layer && layer.getAttribute('data-shown') === 'true' && !document.hidden;
    if (on) {
      const r = layer.getBoundingClientRect(); band.left = r.left; band.top = r.top; band.W = r.width; band.H = r.height; band.dpr = Math.min(2, devicePixelRatio || 1);
      band.clear = r.height < 210 ? 470 : 600; band.night = !!app && app.getAttribute('data-light') === 'night'; watchDensity(); // clear: what the title may take
    }
    if (!on || band.W - band.clear < 40 || band.H < 40) { if (on) style({ visibility: 'hidden' }); return sleep() }
    if (!gl && !open()) return giveUp(); if (gl.isContextLost()) return;
    if (!G && !(G = tools())) return giveUp();
    const back = !awake; awake = true; if (!G.ready) return wake();
    if (back) { if (done && !resized() && V.night === band.night) paintStill(); else { style({ visibility: 'hidden' }); atOnce() } }
    else if (V.night !== band.night) { if (!done && pass < hold) { V.night = band.night; pass = 0 } else if (calm()) atOnce(); else over(band.night) }
    if (!done || resized()) wake();
  }
  let layer = null, app = null, density = null;
  const heard = safe(sync), marks = new MutationObserver(heard), sizes = new ResizeObserver(heard), tree = new MutationObserver(safe(find));
  function find() { // the framework may make its elements again. With a layer, only its ancestors are watched: one loses a child when it goes
    const l = document.getElementById('header-fx'), a = l && l.closest('.app'); tree.disconnect();
    if (!l) tree.observe(document, { childList: true, subtree: true }); else for (let p = l; p; p = p.parentNode) tree.observe(p, { childList: true });
    if (l !== layer || a !== app) {
      sleep(); marks.disconnect(); sizes.disconnect(); layer = l; app = a; if (l) sizes.observe(l);
      for (const e of [l, a]) if (e) marks.observe(e, { attributes: true, attributeFilter: ['data-shown', 'data-light'] });
    }
    if (l && canvas.parentNode !== l) l.append(canvas); sync();
  }
  function watchDensity() { // another screen: the size in CSS px may stay the same
    const q = `(resolution: ${devicePixelRatio}dppx)`; if (density && density.media === q) return;
    if (density) density.removeEventListener('change', heard); density = matchMedia(q); density.addEventListener('change', heard);
  }
  // The title and the buttons lie over the layer, so the pointer is heard on the window. It counts over the page only: a dialog, the
  // palette, a menu and the clear sheet around them stand beside .main, and a panel that lies on the page is an aside
  const onPage = t => !!t.closest && !!t.closest('.main') && !t.closest('aside');
  const point = safe(e => {
    if (awake && band.dpr !== Math.min(2, devicePixelRatio)) sync(); // not every engine tells it
    if (!awake || !G || !G.ready || calm()) return; const x = e.clientX - band.left, y = e.clientY - band.top;
    const on = e.type === 'pointermove' && x >= 0 && y >= 0 && x <= band.W && y <= band.H && onPage(e.target); if (!on && !inside) return;
    inside = on; want = on ? [x / band.W * 2 - 1, y / band.H * 2 - 1] : [0, 0]; if (on) mouse = [x, y]; live = true; if (!raf) last = performance.now(); wake();
  });
  addEventListener('pointermove', point, { passive: true }); document.documentElement.addEventListener('pointerleave', point, { passive: true });
  document.addEventListener('visibilitychange', heard);
  calmer.addEventListener('change', safe(() => { if (awake && G && G.ready && calmer.matches && (enter || live || bent)) { settle(); atOnce(); wake() } }));

  // A context may be lost when the machine sleeps or changes its GPU. All is made again when it comes back, three times at most
  let lives = 3;
  canvas.addEventListener('webglcontextlost', e => {
    if (dead) return; if (!lives--) return giveUp();
    e.preventDefault(); stop(); G = T = V = still = null; settle(); done = false; style({ visibility: 'hidden' });
  });
  canvas.addEventListener('webglcontextrestored', heard);
  safe(find)();
})();
