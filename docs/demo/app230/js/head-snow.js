// Holiday head: a garland of retro bulbs and snow that drifts on the name's line
// (Anton 21.12.2026). Tuned in the mock "Гирлянда и снег в шапке Aura Engine"
// (/mnt/project-files/holiday-snow, its generator gen.js): the engine below is
// that mock's, line for line, and ANTON below is the state he saved there.
//
// From 21 December to 6 January, by the computer's own date. One canvas behind
// the head (the frame's first child at z-index -1 in a frame made its own
// stacking context, .hd-snow-host): over the frame's ground, under the buttons,
// the capsule and the name. The garland hangs along the window's top edge and
// throws its light on the panel; snow falls over it, lands on the name's line
// or on the drift, stays a moment and melts into it; the drift gathers in the
// corners first and stops at its limit, just under the name. A click on a bulb
// (where nothing of the head's own is under the pointer) turns the lights'
// mode, and its name shows under the garland for a moment; the mode is kept
// (localStorage aeGarlandMode). At most 30 frames a
// second; stopped while the window is hidden; none under
// prefers-reduced-motion. For a check outside the season: localStorage
// aeSnow = '1' (always) or '0' (never).

/* eslint-disable */
import { t as tr } from './i18n.js';
import { headCap } from './perf-badge.js';
// ── the mock's parameters (names, ranges, defaults) ──
const MODES=[['steady','Горит'],['twinkle','Мерцание'],['chase','Бегущие огни'],['wave','Волна'],['breathe','Дыхание'],['alt','Чередование'],['sparkle','Искры'],['drift','Перелив цвета'],['auto','Авто-смена']];
const PALS={classic:['#ff3b3b','#2ee66b','#3b8bff','#ffb020','#fff2d6'],warm:['#ffd9a0','#ffe8c2','#ffcf87'],cold:['#cfe8ff','#9fd0ff','#e8f4ff'],rg:['#ff3b3b','#2ee66b','#fff2d6'],rainbow:['#ff4d6d','#ffd23f','#3ee8ff','#7cff6b','#c77dff','#ff9f1c'],aura:['#38bdf8','#8b5cf6','#22d3ee','#a78bfa']};
const PALN={classic:'Классика: красный, зелёный, синий, янтарный, белый',warm:'Тёплый белый',cold:'Холодный белый',rg:'Красный и зелёный',rainbow:'Радуга',aura:'Цвета Aura (голубой, фиолетовый)'};
const S=[
['Провод',[
 ['mL','Отступ слева, px',0,160,1,0],['mR','Отступ справа, px',0,160,1,0],
 ['span','Длина пролёта, px',30,260,1,90],['spanVar','Разброс пролётов',0,1,.01,.55],
 ['sag','Провис, px',0,30,.5,9],['sagVar','Разброс провиса',0,1,.01,.6],
 ['hookY','Высота крючков, px',-4,20,.5,3],['hookVar','Разброс крючков, px',0,12,.5,4],
 ['wireW','Толщина провода',.4,3,.1,1.4],['wireA','Заметность провода',0,1,.01,.9],
 ['seed','Узор провода (номер)',1,999,1,7]]],
['Лампы',[
 ['dens','Ламп на 100 px',2,14,.1,6],['stepVar','Разброс шага',0,1,.01,.5],
 ['size','Размер лампы',.4,2.5,.05,1],['tilt','Хаос наклона, °',0,60,1,14],
 ['bright','Яркость ламп',0,1.5,.01,1],['brightVar','Неравномерность яркости',0,1,.01,.45],
 ['shimmer','Дрожание яркости',0,.6,.01,.1]]],
['Свечение',[
 ['halo','Ореол вокруг лампы',0,1.5,.01,.55],['haloR','Размер ореола, px',3,30,.5,9],
 ['spill','Свет на панель',0,1.5,.01,.24],['spillR','Размер пятна на панели, px',6,70,1,24],
 ['spillY','Пятно ниже лампы, px',0,30,.5,10],['spillFlat','Сплюснутость пятна',.3,1,.01,.75]]],
['Мигание',[
 ['speed','Скорость',.05,4,.01,1],['sharp','Резкость переключения',0,1,.01,.5],
 ['depth','Яркость в «погасшем» виде',0,1,.01,.22],['duty','Доля горящих',.05,.95,.01,.35],
 ['groups','Групп в цикле',2,12,1,4],['waveLen','Длина волны, ламп',2,40,1,10],
 ['autoSec','Авто-смена, секунд',3,60,1,12]]],
['Снег',[
 ['sCount','Количество снежинок',0,2.5,.01,1],['sSize','Размер снежинок',.4,2.5,.01,1],
 ['sSpeed','Скорость падения',.2,3,.01,1],['sWind','Ветер',0,3,.01,1],
 ['sCrys','Доля кристаллов',0,1,.01,.7],['sGlow','Голубое свечение кристаллов',0,1.5,.01,1],
 ['sFade','Бледнеть у самой линии',0,1,.01,.3],
 ['mHold','Замирает на снегу, секунд',0,4,.05,.7],['mTime','Тает, секунд',.2,8,.05,2.2],
 ['mSink','Проседает при таянии, px',0,10,.1,3]]],
['Сугроб',[
 ['dAcc','Скорость накопления',0,5,.01,1],['dTime','Ускорить время снега (только в макете)',1,60,1,1],
 ['dMax','Предел высоты, px',0,40,.5,9],['dCorner','Выше в углах, px',0,40,.5,12],
 ['dCornerW','Ширина угловых сугробов, px',5,250,1,55],['dCatch','Углы ловят снег сильнее',0,10,.1,4],['dSweep','Снег сползает к углам',0,1,.01,.35],['dSlope','Крутизна склонов',.1,2,.01,.6],
 ['dRough','Неровность',0,1,.01,.3],['dSmooth','Сглаженность',0,1,.01,.5],['dAlpha','Плотность снега',0,1,.01,.55],
 ['dSpark','Искорки на снегу',0,1,.01,.4],['dMelt','Таяние',0,3,.01,.2],
 ['dBump','Бугры у предела',0,1,.01,.6],['dBumpW','Ширина бугров, px',10,200,1,34],['dBumpT','Смена бугров',0,1,.01,.2],['dSoft','Мягкость предела',0,1,.01,.6]]],
['Мышкой по снегу',[
 ['brushR','Кисть, радиус px (0 = выкл.)',0,30,1,9],['brushLump','Размер кусочков',.3,3,.01,1],['brushFade','Тают в полёте, с',.3,3,.01,1.2]]],
['Под музыку',[
 ['qSens','Чувствительность к басу',0,1,.01,.5],['qAmt','Сколько ссыпается',0,3,.01,1.5],['qSpots','Мест за удар',1,8,1,3],['qGap','Не чаще раза в, с',.08,1,.01,.2],
 ['qRest','Пауза для сильного удара, с',1,20,.5,5],['qBig','Первый удар после паузы, раз',1,6,.1,3]]]];
const DEF={pal:'classic',mode:'steady',dir:'right',cycle:['steady','twinkle','chase','drift']};
for(const[,rows]of S)for(const r of rows)DEF[r[0]]=r[5];

const ANTON = {"pal": "classic", "mode": "wave", "dir": "right", "cycle": ["steady", "twinkle", "chase", "wave", "breathe", "alt", "sparkle", "drift", "auto"], "mL": 26, "mR": 17, "span": 101, "spanVar": 0.31, "sag": 9, "sagVar": 0.43, "hookY": 0.5, "hookVar": 1.5, "wireW": 1.2, "wireA": 0.35, "seed": 1, "dens": 2.6, "stepVar": 0.33, "size": 1.45, "tilt": 23, "bright": 1.5, "brightVar": 0.56, "shimmer": 0.1, "halo": 0.5, "haloR": 9, "spill": 0.5, "spillR": 15, "spillY": 8, "spillFlat": 0.45, "speed": 1, "sharp": 0.5, "depth": 0.22, "duty": 0.35, "groups": 4, "waveLen": 10, "autoSec": 12, "sCount": 1.01, "sSize": 0.62, "sSpeed": 1, "sWind": 1.01, "sCrys": 0.7, "sGlow": 1, "sFade": 0.3, "mHold": 0.7, "mTime": 2.2, "mSink": 3, "dAcc": 1, "dMax": 6, "dCorner": 6, "dCornerW": 132, "dCatch": 6.1, "dSweep": 0.17, "dSlope": 0.1, "dRough": 0.91, "dSmooth": 0.13, "dAlpha": 1, "dSpark": 0.55, "dMelt": 0.2, "dBump": 0.6, "dBumpW": 34, "dBumpT": 0.2, "dSoft": 0.6, "brushR": 8, "brushLump": 1, "brushFade": 0.59, "dTime": 1};
const P = Object.assign({}, DEF, ANTON, { dTime: 1 });
try { const m = localStorage.getItem('aeGarlandMode'); if (m && MODES.some(x => x[0] === m)) P.mode = m; } catch { /* none kept */ }
let dirty = false, now = 0;

// ── the garland ──
function rng(seed){let x=(seed*2654435761)%2147483647||7;return()=>(x=(x*16807)%2147483647)/2147483647;}
function hang(s){
  const r=rng(P.seed),pal=PALS[P.pal],W=s.W,x0s=Math.max(P.mL,s.x0||0),x1s=W-P.mR,wires=[],bulbs=[];
  let x0=x0s,y0=P.hookY+(r()*2-1)*P.hookVar;
  while(x0<x1s-4){
    let x1=Math.min(x1s,x0+Math.max(15,P.span*(1+P.spanVar*(r()*2-1))));
    if(x1s-x1<P.span*0.35)x1=x1s;
    const y1=P.hookY+(r()*2-1)*P.hookVar,d=Math.max(0,P.sag*(1+P.sagVar*(r()*2-1))),ym=(y0+y1)/2+2*d;
    wires.push([x0,y0,x1,y1,ym]);
    const step=100/P.dens;
    for(let x=x0+step*(0.3+r()*0.5);x<x1-2;x+=step*Math.max(0.15,1+P.stepVar*(r()*2-1)*0.8)){
      const u=(x-x0)/(x1-x0),y=(1-u)**2*y0+2*u*(1-u)*ym+u*u*y1,dy=(2*(1-u)*(ym-y0)+2*u*(y1-ym))/(x1-x0);
      bulbs.push({x,y,a:Math.atan(dy)+(r()*2-1)*P.tilt*Math.PI/180,c:Math.floor(r()*pal.length),i:bulbs.length,ph:r()*6.283,rr:r(),bb:1-P.brightVar*r()});
    }
    x0=x1;y0=y1;
  }
  s.wires=wires;s.bulbs=bulbs;s.lay=1;
}
const clamp=(v,a,b)=>v<a?a:v>b?b:v;
const fr=x=>x-Math.floor(x);
// lit share `duty` of a cycle 0..1 with soft or hard edges
function pulse(x,duty){const d=Math.abs(fr(x)-duty/2),dd=Math.min(d,1-d),e=Math.max(0.002,(1-P.sharp)*0.5*Math.min(duty,1-duty)+0.002);return clamp((duty/2-dd)/e+0.5,0,1);}
function wave(x){const v=0.5+0.5*Math.cos(2*Math.PI*x);const e=(1-P.sharp)*0.5+0.002;return clamp((v-0.5)/e*0.5+0.5,0,1);}
const hash=(a,b)=>fr(Math.sin(a*127.1+b*311.7)*43758.5453);

function curMode(t){
  if(P.mode!=='auto')return P.mode;
  const list=MODES.map(m=>m[0]).filter(m=>m!=='auto');
  return list[Math.floor(t/P.autoSec)%list.length];
}
function dirSign(t){return P.dir==='left'?-1:P.dir==='bounce'?(Math.sin(t*P.speed*0.25)>=0?1:-1):1;}
function level(b,t,m,n){
  const sp=P.speed,dr=dirSign(t),lo=P.depth;
  let v=1;
  switch(m){
    case 'twinkle':v=wave(t*sp*(0.35+b.rr*0.9)+b.ph);break;
    case 'chase':v=pulse((b.i/P.groups)-t*sp*0.8*dr,P.duty);break;
    case 'wave':v=pulse(b.i/P.waveLen-t*sp*0.5*dr,P.duty*1.4>1?1:P.duty*1.4);break;
    case 'breathe':v=wave(t*sp*0.25);break;
    case 'alt':v=pulse(t*sp*0.35+(b.i%P.groups)/P.groups,1/P.groups+(P.duty-0.35)*0.5);break;
    case 'sparkle':{const sl=t*sp*3+b.ph*5,k=Math.floor(sl);v=hash(k,b.i)<P.duty*0.5?clamp(1-fr(sl)*(1.2-P.sharp),0,1):0;break;}
    default:v=1;
  }
  v=lo+(1-lo)*v;
  return v*b.bb*(1-P.shimmer+P.shimmer*(0.5+0.5*Math.sin(t*(4+b.ph)+b.ph*7)));
}
function hexRgb(h){return[parseInt(h.slice(1,3),16),parseInt(h.slice(3,5),16),parseInt(h.slice(5,7),16)];}
function colorOf(b,t,m){
  const pal=PALS[P.pal],c0=pal[b.c%pal.length];
  if(m!=='drift')return c0;
  const x=t*P.speed*0.3+b.i*0.07,k=Math.floor(x),f=fr(x),e=Math.max(0.002,(1-P.sharp)),w=clamp((f-(1-e))/e,0,1);
  const a=hexRgb(pal[(b.c+k)%pal.length]),z=hexRgb(pal[(b.c+k+1)%pal.length]);
  return `rgb(${a.map((v,i)=>Math.round(v+(z[i]-v)*w)).join(',')})`;
}
function drawGarland(s,c,t){
  if(!s.lay)hang(s);
  const m=curMode(t),Z=P.size;
  // (app) a bulb under a button, the capsule or the switch dims and blurs, so their words read
  const L=s.bulbs.map(b=>[level(b,t,m)*(1-DIM*(b.under||0)),colorOf(b,t,m)]);
  c.globalCompositeOperation='lighter';
  s.bulbs.forEach((b,j)=>{const[k,col]=L[j];if(P.spill<=0)return;
    c.save();c.translate(b.x-Math.sin(b.a)*6*Z,b.y+P.spillY*Z);c.scale(1,P.spillFlat);
    const g=c.createRadialGradient(0,0,0,0,0,P.spillR*Z);g.addColorStop(0,col);g.addColorStop(1,'rgba(0,0,0,0)');
    c.globalAlpha=clamp(P.spill*k*0.7*(1-0.6*(b.under||0)),0,1);c.fillStyle=g;c.beginPath();c.arc(0,0,P.spillR*Z,0,6.283);c.fill();c.restore();});
  c.globalCompositeOperation='source-over';c.globalAlpha=P.wireA;c.lineWidth=P.wireW;c.strokeStyle='#123d22';
  for(const[x0,y0,x1,y1,ym]of s.wires){c.beginPath();c.moveTo(x0,y0);c.quadraticCurveTo((x0+x1)/2,ym,x1,y1);c.stroke();}
  c.globalAlpha=1;
  s.bulbs.forEach((b,j)=>{const[k,col]=L[j];
    c.save();if(b.under>0.05)c.filter=`blur(${(BLUR*b.under).toFixed(2)}px)`;c.translate(b.x,b.y);c.rotate(b.a);c.scale(Z,Z);
    c.fillStyle='#0f3a1e';c.fillRect(-1.6,-0.5,3.2,3);
    if(P.halo>0){const g=c.createRadialGradient(0,6,0,0,6,P.haloR);g.addColorStop(0,col);g.addColorStop(1,'rgba(0,0,0,0)');c.globalAlpha=clamp(P.halo*k,0,1);c.fillStyle=g;c.beginPath();c.arc(0,6,P.haloR,0,6.283);c.fill();}
    c.globalAlpha=clamp((0.3+0.7*k)*P.bright,0,1);c.fillStyle=col;
    c.beginPath();c.moveTo(-2.6,2.5);c.quadraticCurveTo(-3.2,8,0,11);c.quadraticCurveTo(3.2,8,2.6,2.5);c.closePath();c.fill();
    c.globalAlpha=clamp(0.5*k*P.bright,0,1);c.fillStyle='#fff';c.beginPath();c.ellipse(-0.8,5.5,0.7,2,0,0,6.283);c.fill();
    c.restore();});
  c.globalAlpha=1;
}

// ── the snow (as in the app) ──
const rnd=(a,b)=>a+Math.random()*(b-a);
function flake(s,top){const z=Math.random()**1.6,cr=z>1-P.sCrys*0.7-0.0001&&P.sCrys>0;
  return{x:rnd(0,s.W),y:top?rnd(-12,-2):rnd(-4,s.H),z,cr,r:(0.6+z*2.1)*(cr?1.5:1)*P.sSize,vy:(10+z*26)*(cr?0.75:1)*P.sSpeed,ph:rnd(0,6.28),f:rnd(0.6,1.4),a:0.35+z*0.55,rot:rnd(0,6.28),vr:rnd(-0.6,0.6)};}
function crystal(c,x,y,r,rot){c.save();c.translate(x,y);c.rotate(rot);c.beginPath();
  for(let i=0;i<6;i++){const a=i*Math.PI/3,ca=Math.cos(a),sa=Math.sin(a);c.moveTo(0,0);c.lineTo(ca*r,sa*r);const bx=ca*r*.55,by=sa*r*.55,b=r*.28;
    c.moveTo(bx,by);c.lineTo(bx+Math.cos(a+.7)*b,by+Math.sin(a+.7)*b);c.moveTo(bx,by);c.lineTo(bx+Math.cos(a-.7)*b,by+Math.sin(a-.7)*b);}
  c.stroke();c.restore();}
let wind=0,gust=0;
function capOf(s){
  const N=s.pile.length,cw=P.dCornerW,key=[P.dMax,P.dCorner,cw,s.W].join();
  if(s.capKey!==key){s.cap=new Float32Array(N);for(let i=0;i<N;i++){const x=i*2;s.cap[i]=P.dMax+P.dCorner*Math.max(Math.exp(-x/cw),Math.exp(-(s.W-x)/cw));}s.capKey=key;}
}
// how much of a corner a place is: 1 at the frame's edge, 0 far from it
const cornerOf=(s,x)=>Math.max(Math.exp(-x/P.dCornerW),Math.exp(-(s.W-x)/P.dCornerW));
function depositAt(s,x,amt){
  amt*=1+P.dCatch*cornerOf(s,x);   // the corners hold more of what falls (Anton: they fill first)
  const p=s.pile,N=p.length,ci=clamp(Math.round(x/2),0,N-1),sp=Math.max(1,Math.round(2+(1-P.dRough)*5)),a=amt*(1+P.dRough*(Math.random()*2-1))*2/(sp+1);
  for(let q=-sp;q<=sp;q++){const j=ci+q;if(j>=0&&j<N)p[j]+=a*(0.5+0.5*Math.cos(Math.PI*q/(sp+1)));}
}
// slow value noise over x and time, 0..1: where the drift's top swells and sinks
function bumpN(x,t){const ix=Math.floor(x),it=Math.floor(t),u=x-ix,v=t-it,a=u*u*(3-2*u),b=v*v*(3-2*v),
  h=(i,j)=>hash(i*1.37+0.5,j*2.11+7.3),p=h(ix,it)+(h(ix+1,it)-h(ix,it))*a,q=h(ix,it+1)+(h(ix+1,it+1)-h(ix,it+1))*a;return p+(q-p)*b;}
// The limit holds the drift softly (Anton 21.12): it is not a flat ceiling but one that
// swells and sinks in slow bumps, so at its peak the drift thaws in some places and grows in others.
function capNow(s,t){
  const N=s.pile.length;if(!s.capE||s.capE.length!==N)s.capE=new Float32Array(N);
  const w=Math.max(4,P.dBumpW)/2,tt=t*P.dBumpT*0.25,amp=P.dBump;
  for(let i=0;i<N;i++){const n=bumpN(i/w,tt)*0.65+bumpN(i/w*2.3+17,tt*1.7)*0.35;s.capE[i]=s.cap[i]*(1+amp*(n*1.6-0.8));}
}
const surfAt=(s,x)=>s.H-s.pile[clamp(Math.round(x/2),0,s.pile.length-1)];
// one step of the snow's own time (the mock can run it faster: a time-lapse)
function simSnow(s,dt,t){
  const n=Math.round(Math.max(0,Math.min(200,s.W*s.H/1000*0.44*P.sCount)));
  if(dirty||s.flakes.length!==n)s.flakes=Array.from({length:n},()=>flake(s,false));
  capOf(s);capNow(s,t);
  const p=s.pile,N=p.length,ce=s.capE;
  for(const f of s.flakes){
    f.y+=f.vy*dt;f.x+=(Math.sin(t*f.f+f.ph)*(6+f.z*8)+(wind+gust)*P.sWind*(0.4+f.z))*dt;f.rot+=f.vr*dt;
    if(f.x<-8)f.x+=s.W+16;if(f.x>s.W+8)f.x-=s.W+16;
    const surf=surfAt(s,f.x);
    if(f.y>=surf-f.r*0.4){
      // it lands on the drift's top (or the line), stays, then melts into it
      if(f.x>=0&&f.x<=s.W&&s.melts.length<600)s.melts.push({x:f.x,r:f.r,cr:f.cr,rot:f.rot,a:f.a,age:0,mass:f.r*0.5*P.dAcc,given:0});
      Object.assign(f,flake(s,true));
    }
  }
  for(const m of s.melts){
    m.age+=dt;
    const u=m.age<P.mHold?0:Math.min(1,(m.age-P.mHold)/P.mTime),give=m.mass*u-m.given;
    if(give>0){depositAt(s,m.x,give);m.given+=give;}
  }
  s.melts=s.melts.filter(m=>m.age<P.mHold+P.mTime);
  // the snow creeps towards the nearer corner while the corner has room
  if(P.dSweep>0){const mid=N>>1,k=P.dSweep*dt*0.8;
    for(let i=1;i<=mid;i++){const f=p[i]*k;if(f>0&&p[i-1]+f<=ce[i-1]){p[i]-=f;p[i-1]+=f;}}
    for(let i=N-2;i>=mid;i--){const f=p[i]*k;if(f>0&&p[i+1]+f<=ce[i+1]){p[i]-=f;p[i+1]+=f;}}}
  const lim=P.dSlope*2;
  for(let pass=0;pass<2;pass++)for(let i=0;i<N-1;i++){const d=p[i]-p[i+1];if(Math.abs(d)>lim){const m=(Math.abs(d)-lim)/2;if(d>0){p[i]-=m;p[i+1]+=m;}else{p[i]+=m;p[i+1]-=m;}}}
  if(P.dSmooth>0){const k=P.dSmooth*0.25;let prev=p[0];for(let i=1;i<N-1;i++){const cur=p[i];p[i]+=(prev+p[i+1]-2*cur)*k;prev=cur;}}
  // above the limit the snow thaws back to it: softly, not cut flat
  const back=0.15+(1-P.dSoft)*4;
  for(let i=0;i<N;i++){let h=p[i]-dt*0.02*P.dMelt;const over=h-ce[i];if(over>0)h-=over*Math.min(1,back*dt);p[i]=clamp(h,0,s.cap[i]*(1+P.dBump));}
}
function paintSnow(s,c,t,st){
  const p=s.pile,N=p.length,fadeH=Math.min(18,s.H*0.25);
  for(const f of s.flakes){
    const surf=surfAt(s,f.x);
    let a=f.a;const left=surf-f.y;if(left<fadeH)a*=Math.max(1-P.sFade,left/fadeH);if(f.y<4)a*=Math.max(0,f.y/4+0.5);
    if(f.cr){c.strokeStyle=`rgba(200,235,255,${a*(0.75+0.25*Math.sin(st*3+f.ph))})`;c.lineWidth=0.7;c.shadowColor='rgba(56,189,248,0.9)';c.shadowBlur=4*P.sGlow;crystal(c,f.x,f.y,f.r*1.6,f.rot);c.shadowBlur=0;}
    else{c.fillStyle=`rgba(230,242,255,${a})`;c.beginPath();c.arc(f.x,f.y,f.r,0,6.283);c.fill();}
  }
  if(P.dAlpha>0){
    c.beginPath();c.moveTo(0,s.H);c.lineTo(0,s.H-p[0]);
    for(let i=1;i<N-1;i++){const x=i*2,y=s.H-p[i],nx=x+1,ny=s.H-(p[i]+p[i+1])/2;c.quadraticCurveTo(x,y,nx,ny);}
    c.lineTo(s.W,s.H-p[N-1]);c.lineTo(s.W,s.H);c.closePath();
    const top=s.H-Math.max(P.dMax+P.dCorner,1),g=c.createLinearGradient(0,top,0,s.H);
    g.addColorStop(0,`rgba(240,248,255,${P.dAlpha})`);g.addColorStop(1,`rgba(170,200,232,${P.dAlpha*0.75})`);
    c.fillStyle=g;c.fill();
    c.lineWidth=0.8;
    for(let i=0;i<N-1;i++){const h=(p[i]+p[i+1])/2;if(h<0.3)continue;c.strokeStyle=`rgba(255,255,255,${Math.min(1,h/3)*P.dAlpha*0.9})`;c.beginPath();c.moveTo(i*2,s.H-p[i]);c.lineTo(i*2+2,s.H-p[i+1]);c.stroke();}
    if(P.dSpark>0)for(let i=0;i<N;i+=3){if(p[i]<1.5)continue;const k=hash(i,Math.floor(t*1.5+i*0.13));if(k<P.dSpark*0.12){c.fillStyle=`rgba(255,255,255,${0.9*(1-fr(t*1.5+i*0.13))})`;c.fillRect(i*2,s.H-p[i]+0.5+hash(i,3)*Math.min(4,p[i]-1),1,1);}}
  }
  // the landed flakes over the drift: on its top, still for a moment, then
  // sinking straight down into it and turning into it as they melt
  for(const m of s.melts){
    const u=m.age<P.mHold?0:Math.min(1,(m.age-P.mHold)/P.mTime),surf=surfAt(s,m.x);
    const y=surf-m.r*0.4+P.mSink*u*u,a=m.a*(1-u)**1.4,r=m.r*(1-0.35*u);
    if(a<0.01)continue;
    if(m.cr){c.strokeStyle=`rgba(${Math.round(200+40*u)},${Math.round(235+10*u)},255,${a})`;c.lineWidth=0.7;c.shadowColor='rgba(56,189,248,0.9)';c.shadowBlur=4*P.sGlow*(1-u);crystal(c,m.x,y,r*1.6,m.rot);c.shadowBlur=0;}
    else{c.fillStyle=`rgba(235,245,255,${a})`;c.beginPath();c.arc(m.x,y,r,0,6.283);c.fill();}
  }
}

// ── the mouse sweeps the drift (Anton 21.12): the snow under the cursor breaks off
// in lumps and powder that fly down over the interface and melt away in flight ──
// x, y, vx, vy: the cursor in the canvas (app px, px/s); out gets the pieces, in app px
function sweep(s,x,y,vx,vy,out){
  const p=s.pile,N=p.length,r=P.brushR;if(r<=0||!N)return;
  const i0=Math.max(0,Math.floor((x-r)/2)),i1=Math.min(N-1,Math.ceil((x+r)/2));
  for(let i=i0;i<=i1;i++){
    const dx=i*2-x;if(Math.abs(dx)>r)continue;
    const keep=clamp(s.H-(y+Math.sqrt(r*r-dx*dx)),0,p[i]),cut=p[i]-keep;
    if(cut<0.15)continue;
    p[i]=keep;
    // the cut: a few lumps and a breath of powder, as much as there was snow
    let area=cut*2;
    while(area>0&&out.length<900){
      const lump=Math.random()<0.55,sz=lump?rnd(0.7,1.9)*P.brushLump:rnd(0.3,0.6);
      area-=lump?sz*sz*2.2:sz*sz*6;
      out.push({x:i*2+rnd(-1,1),y:s.H-keep-rnd(0,cut),vx:vx*rnd(0.15,0.45)+rnd(-18,18),vy:vy*rnd(0.1,0.35)-rnd(lump?0:8,lump?40:30),
        r:sz,lump,age:0,life:(lump?rnd(0.8,1.3):rnd(0.4,0.9))*P.brushFade,spin:rnd(0,6.28),a:rnd(0.75,1)});
    }
  }
}
// ── a bass hit, from the player's bars (48 bands, 0…255, ~30 a second) ──
// The bass (bands 2…12) against its own level of the last half second: a jump
// over it, while rising, is a hit (k 0…1); none closer than qGap s to the last.
function bassHit(h,raw,tm){
  let b=0;for(let i=2;i<13;i++)b+=raw[i]||0;b/=11*255;
  const avg=h.avg??b,rising=b>(h.last??b);h.last=b;
  h.avg=avg+(b-avg)*0.12;
  const need=0.02+0.14*(1-P.qSens),over=b-avg;
  if(over>need&&rising&&b>0.12&&tm-(h.at||0)>P.qGap){
    // after a long quiet the first hit takes more (Anton 21.12): up to qBig times, as
    // the snow had time to settle; then the usual amount again
    const rest=h.at?tm-h.at:1e9;h.at=tm;
    const boost=1+(P.qBig-1)*clamp((rest-1)/Math.max(0.5,P.qRest),0,1);
    return Math.min(1,0.45+(over-need)*5)*boost;}
  return 0;
}
// ── the music shakes the drift (Anton 21.12): on a strong bass hit the snow slips
// off in a few places and falls in pieces, like the swept snow; k: the hit, 0…1 ──
function quake(s,k,out){
  const p=s.pile,N=p.length;if(!N||P.qAmt<=0)return;
  // k over 1: a hit after a long quiet, more places and deeper
  const boost=Math.max(1,k);k=Math.min(1,k);
  const spots=Math.max(1,Math.round(P.qSpots*(0.5+k*0.7)*rnd(0.7,1.3)*boost));
  for(let n=0;n<spots;n++){
    // a place with snow: of a few tried, the deepest
    let at=-1,top=0;for(let t=0;t<6;t++){const i=Math.floor(Math.random()*N);if(p[i]>top){top=p[i];at=i;}}
    if(at<0||top<1)continue;
    const w=Math.round(rnd(2,6)*(0.7+k*0.6)*Math.sqrt(boost)),depth=Math.min(top*0.95,top*rnd(0.25,0.6)*P.qAmt*k*Math.sqrt(boost));
    for(let q=-w;q<=w;q++){
      const j=at+q;if(j<0||j>=N)continue;
      const cut=Math.min(p[j],depth*(0.5+0.5*Math.cos(Math.PI*q/(w+1))));if(cut<0.1)continue;
      p[j]-=cut;let area=cut*2;
      while(area>0&&out.length<900){
        const lump=Math.random()<0.6,sz=lump?rnd(0.6,1.6)*P.brushLump:rnd(0.3,0.55);
        area-=lump?sz*sz*2.2:sz*sz*6;
        out.push({x:j*2+rnd(-1,1),y:s.H-p[j]-rnd(0,cut),vx:rnd(-12,12),vy:rnd(-6,lump?20:10),
          r:sz,lump,age:0,life:(lump?rnd(0.8,1.3):rnd(0.4,0.9))*P.brushFade,spin:rnd(0,6.28),a:rnd(0.7,1)});
      }
    }
  }
}
// the pieces in flight: gravity, the air (powder is held more), melting
function fallStep(list,dt,k){
  for(const q of list){
    q.age+=dt;
    const drag=q.lump?0.9:4.5;
    q.vy+=(q.lump?520:300)*k*dt;q.vx+=(wind+gust)*P.sWind*k*dt*(q.lump?0.3:1.5);
    q.vx*=Math.max(0,1-drag*dt);q.vy*=Math.max(0,1-drag*0.35*dt);
    q.x+=q.vx*dt;q.y+=q.vy*dt;q.r*=1-dt*0.35/Math.max(0.2,P.brushFade);
  }
  let n=0;for(const q of list)if(q.age<q.life&&q.y<innerHeight+20)list[n++]=q;list.length=n;
}
function fallPaint(c,list,k){
  for(const q of list){
    const u=q.age/q.life,a=q.a*(1-u)*(1-u*0.4),r=q.r*k;if(a<0.02||r<0.15)continue;
    if(q.lump){c.fillStyle=`rgba(236,245,255,${a})`;c.beginPath();c.arc(q.x,q.y,r,0,6.283);c.arc(q.x+Math.cos(q.spin)*r*0.7,q.y+Math.sin(q.spin)*r*0.5,r*0.7,0,6.283);c.fill();
      c.fillStyle=`rgba(150,185,225,${a*0.45})`;c.beginPath();c.arc(q.x+r*0.3,q.y+r*0.35,r*0.55,0,6.283);c.fill();}
    else{c.fillStyle=`rgba(225,240,255,${a*0.7})`;c.beginPath();c.arc(q.x,q.y,r,0,6.283);c.fill();}
  }
}
let st = 0;   // the snow's own clock

// ── in the app ──
const FPS = 30;
const reduced = () => !!window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
function forced() { try { return localStorage.getItem('aeSnow'); } catch { return null; } }

/// 21 Dec – 1 Jan, local time.
export function snowSeason(d = new Date()) {
    const f = forced();
    if (f === '1') return true;
    if (f === '0') return false;
    const m = d.getMonth(), day = d.getDate();
    return (m === 11 && day >= 21) || (m === 0 && day <= 6);
}

/// The snowflake at the left of the head's capsule (Anton 21.12): only in the
/// season; on for everyone at first. A press puts the snow and the lights out
/// (the flake goes dim), another brings them back (the snow starts anew).
const OFF_KEY = 'aeHolidayOff';
const userOff = () => { try { return localStorage.getItem(OFF_KEY) === '1'; } catch (_) { return false; } };
const FLAKE_SVG = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" aria-hidden="true">'
    + '<path d="M8 1.5v13M2.4 4.75l11.2 6.5M2.4 11.25l11.2-6.5"/>'
    + '<path d="M6.3 2.6 8 4.1l1.7-1.5M6.3 13.4 8 11.9l1.7 1.5M2.6 6.9l2.2.4-.4-2.1M13.4 9.1l-2.2-.4.4 2.1M2.6 9.1l2.2-.4-.4 2.1M13.4 6.9l-2.2.4.4-2.1"/></svg>';
let btn = null;
function flakeButton(season) {
    if (!season) {
        document.querySelector('.hd-snow-sep')?.remove();
        btn?.remove(); btn = null;
        return;
    }
    const cap = headCap();
    if (!cap) return;
    if (!btn) {
        btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'hd-ib hd-snow-btn';
        btn.innerHTML = FLAKE_SVG;
        btn.addEventListener('click', () => {
            try { localStorage.setItem(OFF_KEY, userOff() ? '0' : '1'); } catch (_) {}
            run();
        });
        const sep = document.createElement('span');
        sep.className = 'hd-sep hd-snow-sep';
        cap.prepend(btn, sep);
    }
    const off = userOff();
    btn.classList.toggle('off', off);
    btn.setAttribute('aria-pressed', String(!off));
    btn.title = tr(off ? 'holiday.on' : 'holiday.off');
    btn.setAttribute('aria-label', btn.title);
}

const NAME_GAP = 12;   // px between the version and the first hook
let cv = null, ctx = null, raf = 0, last = 0, acc = 0, dpr = 1, R = 0;
const s = { W: 0, H: 0, pile: new Float32Array(2), flakes: [], melts: [], lay: null };

const head = () => document.querySelector('#converterPanel > h2');
/// The window's rounded frame: the Library shell, or the compact panel.
function frameEl() {
    return (document.body.classList.contains('win-landscape') && document.getElementById('lsShell'))
        || document.getElementById('converterPanel');
}

/// The canvas follows the head: in the window's frame (whichever shows), from
/// its top to the name's line. A new width hangs the garland again and starts
/// the drift over.
function fit() {
    const h2 = head(), fr = frameEl();
    if (!h2 || !fr) return false;
    if (cv.parentElement !== fr) {
        cv.parentElement?.classList.remove('hd-snow-host');
        fr.classList.add('hd-snow-host');
        fr.prepend(cv);
        document.body.classList.add('hd-snow-on');
    }
    const r = h2.getBoundingClientRect(), f = fr.getBoundingClientRect(), cs = getComputedStyle(fr);
    const b = parseFloat(cs.borderTopWidth) || 0;
    const w = Math.round(f.width - 2 * b), h = Math.round(r.bottom - 1 - (f.top + b));
    if (h < 8 || w < 40 || r.width === 0) return false;
    const d = Math.min(2, window.devicePixelRatio || 1);
    R = Math.max(0, (parseFloat(cs.borderTopLeftRadius) || 0) - b);
    // The garland starts after the name and its version, so the lamps never cross the
    // letters (Anton 21.12): their right edge in the canvas plus a gap of NAME_GAP.
    let x0 = 0;
    for (const el of h2.querySelectorAll('.ht-main, .hd-ver')) {
        const q = el.getBoundingClientRect();
        if (q.width > 0) x0 = Math.max(x0, q.right - f.left - b + NAME_GAP);
    }
    if (x0 > w * 0.6) x0 = 0;
    if (Math.abs(x0 - (s.x0 || 0)) > 3) { s.x0 = Math.round(x0); s.lay = null; }
    if (w !== s.W || h !== s.H || d !== dpr) {
        s.W = w; s.H = h; dpr = d;
        cv.width = Math.round(w * d); cv.height = Math.round(h * d);
        cv.style.width = w + 'px'; cv.style.height = h + 'px';
        s.lay = null; s.flakes = []; s.melts = []; s.pile = new Float32Array(Math.ceil(w / 2) + 2); s.capKey = '';
    }
    return true;
}

function frame(ms) {
    raf = requestAnimationFrame(frame);
    const t = ms / 1000, dt = Math.min(0.1, t - (last || t));
    last = t; acc += dt; now = t;
    if (acc < 1 / FPS - 0.002) return;
    const step = Math.min(0.1, acc); acc = 0;
    if (!fit()) { ctx.clearRect(0, 0, cv.width, cv.height); return; }
    const n = Math.max(1, Math.ceil(step / 0.05)), sd = step / n;
    for (let q = 0; q < n; q++) {
        st += sd;
        wind = Math.sin(st * 0.13) * 6 + Math.sin(st * 0.051) * 4;
        gust += ((Math.random() < 0.004 * sd * 30 ? rnd(6, 14) : 0) - gust * 0.6) * sd;
        simSnow(s, sd, st);
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, s.W, s.H);
    ctx.save();
    if (R > 0) { ctx.beginPath(); ctx.roundRect(0, 0, s.W, s.H + R, [R, R, 0, 0]); ctx.clip(); }
    // the Library look's head cells give their dark ground to this canvas
    // (css: body.hd-snow-on), so it lies under the garland, not over it
    if (document.body.classList.contains('win-landscape')) {
        const g = ctx.createLinearGradient(0, 0, 0, s.H);
        g.addColorStop(0, 'rgba(2, 6, 23, 0.5)'); g.addColorStop(1, 'rgba(2, 6, 23, 0.2)');
        ctx.fillStyle = g; ctx.fillRect(0, 0, s.W, s.H);
    }
    if (!s.lay) { hang(s); underAt = 0; }
    markUnder(ms);
    drawGarland(s, ctx, t);
    paintSnow(s, ctx, t, st);
    ctx.restore();
    fallFrame(step);
}

/// The mouse over the drift sweeps it (Anton 21.12): what it cuts flies down over
/// the whole window on a canvas of its own (fixed, never in the way of a click),
/// melting in flight; the snow that keeps falling fills the place again.
let fv = null, fc = null, lx = null, ly = 0, lt = 0;
const falling = [];
function onSweep(e) {
    if (!cv || !raf || !s.pile.length) { lx = null; return; }
    const r = cv.getBoundingClientRect(), x = e.clientX - r.left, y = e.clientY - r.top, tm = performance.now() / 1000;
    if (x < -P.brushR || x > s.W + P.brushR || y < -P.brushR || y > s.H + P.brushR) { lx = null; return; }
    if (lx !== null) {
        const dt = Math.max(0.008, tm - lt), vx = clamp((x - lx) / dt, -2500, 2500), vy = clamp((y - ly) / dt, -2500, 2500);
        const n = Math.max(1, Math.ceil(Math.hypot(x - lx, y - ly) / Math.max(2, P.brushR * 0.5))), out = [];
        for (let j = 1; j <= n; j++) sweep(s, lx + (x - lx) * j / n, ly + (y - ly) * j / n, vx, vy, out);
        for (const q of out) { q.x += r.left; q.y += r.top; falling.push(q); }
    }
    lx = x; ly = y; lt = tm;
}
/// The player's bars (player.js, ~30 a second, 48 bands, 0…255) as they come:
/// a strong rise of the bass over its own recent level is a hit, and a hit
/// shakes some snow off the drift (quake above). Nothing while the head is still.
const hits = {};
export function headSnowSound(raw) {
    if (!cv || !raf || !raw || raw.length < 14 || !s.pile.length) return;
    const k = bassHit(hits, raw, performance.now() / 1000);
    if (k > 0) {
        const out = [], r = cv.getBoundingClientRect();
        quake(s, k, out);
        for (const q of out) { q.x += r.left; q.y += r.top; falling.push(q); }
    }
}
function fallFrame(dt) {
    if (!falling.length) { if (fv?.dataset.dirty) { fc.clearRect(0, 0, fv.width, fv.height); delete fv.dataset.dirty; } return; }
    if (!fv) {
        fv = document.createElement('canvas');
        fv.className = 'hd-snow-fall';
        fv.setAttribute('aria-hidden', 'true');
        fc = fv.getContext('2d');
        document.body.appendChild(fv);
    }
    const w = Math.round(innerWidth * dpr), h = Math.round(innerHeight * dpr);
    if (fv.width !== w || fv.height !== h) { fv.width = w; fv.height = h; }
    fc.setTransform(dpr, 0, 0, dpr, 0, 0);
    fc.clearRect(0, 0, innerWidth, innerHeight);
    fallStep(falling, dt, 1);
    fallPaint(fc, falling, 1);
    fv.dataset.dirty = '1';
}

/// A press on a bulb is this module's, not the window's: Windows takes a
/// press that starts the window's drag (main.js) whole, and no click or double
/// click reaches the page after it. So here: the press moves more than a few
/// px, and the window's drag starts then (the window goes with the mouse as
/// before); it is let go where it was, and that is a click; two such clicks
/// in a double click's time are a double click (landscape.js maximizes or
/// restores); a single one, once that time is over, turns the lights' mode
/// (in the order Anton ticked in the mock). A press anywhere else in the head
/// is the window's, as before.
const DBL_MS = 320, SLOP_PX = 4;
let press = null, lastUp = 0, pending = 0;
function onBulb(e) {
    if (!cv || !s.bulbs) return false;
    if (e.target.closest?.('button, a, input, select, textarea, [role="button"], .hd-cap, #headCap')) return false;
    const r = cv.getBoundingClientRect(), x = e.clientX - r.left, y = e.clientY - r.top;
    if (y < -4 || y > s.H) return false;
    // only on a bulb itself
    return s.bulbs.some(b => Math.hypot(b.x - x, b.y + 6 * P.size - y) < 5 * P.size + 2);
}
function startDrag() {
    try { window.__TAURI__?.window?.getCurrentWindow?.()?.startDragging?.(); } catch (_) { /* not in the app */ }
}
function onDown(e) {
    if (e.button !== 0 || !onBulb(e)) return;
    e.preventDefault();
    e.stopImmediatePropagation();   // main.js would start the drag at once
    press = { x: e.screenX, y: e.screenY, cx: e.clientX, cy: e.clientY, target: e.target };
    window.addEventListener('mousemove', onMove, true);
    window.addEventListener('mouseup', onUp, true);
}
function endPress() {
    window.removeEventListener('mousemove', onMove, true);
    window.removeEventListener('mouseup', onUp, true);
    press = null;
}
function onMove(e) {
    if (!press) return;
    if (!(e.buttons & 1)) { endPress(); return; }
    if (Math.hypot(e.screenX - press.x, e.screenY - press.y) < SLOP_PX) return;
    endPress();
    clearTimeout(pending); pending = 0; lastUp = 0;
    startDrag();
}
function onUp(e) {
    if (!press) return;
    const p = press;
    endPress();
    e.stopImmediatePropagation();
    const now = performance.now();
    if (now - lastUp < DBL_MS) {
        // the second click: the page's own double click follows and the head
        // (landscape.js) maximizes or restores; the lights stay as they are
        clearTimeout(pending); pending = 0; lastUp = 0;
        return;
    }
    lastUp = now;
    clearTimeout(pending);
    pending = setTimeout(() => {
        pending = 0; lastUp = 0;
        const list = P.cycle.length ? P.cycle : ['steady'];
        P.mode = list[(list.indexOf(P.mode) + 1) % list.length];
        try { localStorage.setItem('aeGarlandMode', P.mode); } catch { /* not kept */ }
        showTip(p.cx);
    }, DBL_MS);
}

/// The new mode's name, for a moment, under the garland where it was clicked.
let tip = null, tipTimer = 0;
function showTip(x) {
    if (!cv) return;
    if (!tip) {
        tip = document.createElement('div');
        tip.className = 'hd-garland-tip';
        tip.setAttribute('role', 'status');
        document.body.appendChild(tip);
    }
    const r = cv.getBoundingClientRect();
    const low = s.bulbs.reduce((m, b) => Math.max(m, b.y), 0) + 13 * P.size;
    tip.textContent = tr('holiday.mode', { mode: tr('holiday.' + P.mode) });
    tip.style.top = Math.round(r.top + low + 6) + 'px';
    const w = tip.offsetWidth || 120, vw = document.documentElement.clientWidth;
    tip.style.left = Math.round(Math.max(6, Math.min(vw - w - 6, x - w / 2))) + 'px';
    tip.classList.remove('on'); void tip.offsetWidth; tip.classList.add('on');
    clearTimeout(tipTimer);
    tipTimer = setTimeout(() => tip?.classList.remove('on'), 1400);
}

/// Which bulbs hang under the head's controls: 1 under one, fading to 0 a few
/// px away. Measured twice a second, not on every frame.
const DIM = 0.7, BLUR = 1.8, DIM_PAD = 7;
let underAt = 0;
function markUnder(now) {
    if (!s.bulbs || now - underAt < 500) return;
    underAt = now;
    const c = cv.getBoundingClientRect();
    const rs = [...document.querySelectorAll('#converterPanel > .app-head-bar button, #headCap, .hd-cap')]
        .map(el => el.getBoundingClientRect()).filter(r => r.width > 0)
        .map(r => ({ l: r.left - c.left, t: r.top - c.top, r: r.right - c.left, b: r.bottom - c.top }));
    for (const b of s.bulbs) {
        const bx = b.x, by = b.y + 6 * P.size;
        let u = 0;
        for (const r of rs) {
            const dx = Math.max(r.l - bx, 0, bx - r.r), dy = Math.max(r.t - by, 0, by - r.b);
            u = Math.max(u, 1 - Math.hypot(dx, dy) / DIM_PAD);
        }
        b.under = clamp(u, 0, 1);
    }
}

function run() {
    const season = snowSeason();
    flakeButton(season);
    const want = season && !userOff() && !reduced() && !document.hidden;
    if (want && !cv) {
        cv = document.createElement('canvas');
        cv.className = 'hd-snow';
        cv.setAttribute('aria-hidden', 'true');
        ctx = cv.getContext('2d');
        s.W = s.H = 0;
    }
    if (want && !raf) { last = 0; acc = 0; raf = requestAnimationFrame(frame); }
    if (!want && raf) { cancelAnimationFrame(raf); raf = 0; }
    if ((!season || userOff() || reduced()) && cv) {
        cv.parentElement?.classList.remove('hd-snow-host');
        document.body.classList.remove('hd-snow-on');
        cv.remove(); cv = ctx = null;
        falling.length = 0; fv?.remove(); fv = fc = null;
    }
}

/// Called once at start (player.js, after the name is mounted). Checks the
/// date again every ten minutes: on 21 Dec it comes, on 7 Jan it goes, in a
/// window left open over midnight too.
let started = false;
export function startHeadSnow() {
    if (started) return;
    started = true;
    run();
    document.addEventListener('visibilitychange', run);
    window.addEventListener('mousedown', onDown, true);
    window.addEventListener('mousemove', onSweep, { passive: true });
    window.matchMedia?.('(prefers-reduced-motion: reduce)').addEventListener?.('change', run);
    setInterval(run, 10 * 60 * 1000);
}
