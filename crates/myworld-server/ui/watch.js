"use strict";
const $ = s => document.querySelector(s);
const paths={plug:"M12 5v14M5 12h14",live:"M4 8v-4h4M16 4h4v4M20 16v4h-4M8 20H4v-4 M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0",prev:"M6 5v14M18 5l-9 7 9 7Z",next:"M18 5v14M6 5l9 7-9 7Z",pause:"M9 5v14M15 5v14",play:"M7 4v16l12-8Z",close:"M6 6l12 12M6 18L18 6",history:"M3 5v5h5M3 10a9 9 0 1 1 2 8M12 7v5l4 2"};
function icon(name,size=17){
 return '<svg width="'+size+'" height="'+size+'" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="'+paths[name]+'"/></svg>';
}
document.querySelectorAll("[data-icon]").forEach(i=>i.innerHTML=icon(i.dataset.icon));
const storeKey="mw/viewer";
let key=location.hash.slice(1)||sessionStorage.getItem(storeKey)||"";
if(location.hash) history.replaceState(null,"","/watch");
const canvas=$("#grid"),ctx=canvas.getContext("2d");
const names=["#76f1bf","#ffb367","#b49bff","#59cef9","#ff82ab","#f3da6d","#96ef79","#ff9588"];
const colors={0:"#172e41",2:"#647ecc",4:"#318980",7:"#47536f",9:"#ffb365",13:"#b988fa",23:"#337ab6",24:"#65ebfc",25:"#385586",30:"#ab7551",31:"#f37d88",83:"#478bb1",84:"#5fffe9"};
let data,frame,actors=[],selected,live=true,playing=false,local=false,over=null,geometry;
let current=0,latest=0,seq=0,timer,sliderDelay;
const label=s=>s.charAt(0).toUpperCase()+s.slice(1);
const tag=t=>"T+"+String(t).padStart(4,"0");
const hue=n=>names[actors.indexOf(n)%names.length]||"#afd1de";
const paint=n=>colors[n]||"hsl("+(n*137%360)+" 47% 57%)";
function node(tag,text,cl){
 const el=document.createElement(tag);
 if(text!=null) el.textContent=text;
 if(cl) el.className=cl;
 return el;
}
function avatar(n){
 const i=actors.indexOf(n);
 const ear=["M3 1h2v2H3zM11 1h2v2h-2z","M7 0h2v3H7z","M1 1h3v3H1zM12 1h3v3h-3z","M5 2h6v2H5z"][i%4];
 const holder=node("span",null,"portrait");
 holder.innerHTML='<svg width="25" height="25" viewBox="0 0 16 16" fill="currentColor" shape-rendering="crispEdges"><path d="'+ear+' M3 3h10v2h2v7h-3v2H9v-2H7v2H4v-2H1V5h2z"/><path fill="#132233" d="M3 6h10v4H3z"/><path fill="currentColor" d="M5 7h2v2H5zM9 7h2v2H9z"/></svg>';
 return holder;
}
function makeRoster(){
 $("#list").replaceChildren();$("#count").textContent=String(actors.length).padStart(2,"0");
 actors.forEach(n=>{
  const row=node("button",null,"person");row.style.setProperty("--c",hue(n));
  row.append(avatar(n),node("strong",label(n)),node("div",null,"spacer"),node("span","","mono"));
  row.onclick=()=>choose(n);$("#list").append(row);
 });
}
function choose(n){
 selected=n;render();
}
function events(){
 return data.frames.flatMap(f=>f.events.map(e=>({...e,tick:f.tick}))).reverse();
}
function describe(e){
 if(e.kind==="generation")return "第 "+e.generation+" 代进入 · "+e.arrived.map(label).join("、");
 if(e.kind==="observe")return "请求局部观察";
 if(e.kind==="confirmed")return "确认收到 "+tag(e.observation)+" 的观察";
 if(e.kind==="message")return "收到 "+label(e.from)+" 的消息 · "+e.text;
 const a=e.plan.request.action;
 const body={move:"移动 ("+a.dx+", "+a.dy+")",operate:"操作 "+a.code+" · ("+a.x+", "+a.y+")",say:"发言 · "+a.text,wait:"等待"}[a.kind];
 if(e.kind==="queued")return "预约 "+tag(e.plan.tick)+"  "+body;
 if(e.kind==="cancelled")return "取消 "+body;
 return body+(e.plan.status==="unreachable"?" · 不可达":"");
}
function log(){
 const el=$("#events"),old=el.scrollTop;
 el.replaceChildren();
 const list=events().filter(e=>$("#filter").value==="all"||e.actor===selected);
 if(!list.length){
   const box=node("div",null,"empty");
   const mark=node("i");mark.innerHTML=icon("history",30);
   box.append(mark,node("b","最近没有活动"),node("span","观察、行动和消息会显示在这里"));
   el.append(box);
 }
 for(const e of list.slice(0,150)){
   const item=node("button",null,"event"),line=node("span");
   item.style.setProperty("--c",hue(e.actor));line.append(node("b",e.kind==="generation"?"换代":label(e.actor)),document.createTextNode(describe(e)));
   item.append(node("span",tag(e.tick),"mono"),line);
   item.onclick=()=>{selected=e.actor||e.arrived[0];local=e.kind==="observe";seek(e.tick);};
   el.append(item);
 }
 el.scrollTop=old;
}
function render(){
 const roster=Object.keys(frame.positions);
 if(actors.join(",")!==roster.join(",")){
   actors=roster;selected=actors.includes(selected)?selected:actors[0];makeRoster();
 }
 $("#world").textContent=data.world+(frame.generation?"  /  第 "+frame.generation+" 代":"")+"  /  每步 "+(data.tick_ms/1000)+" 秒";
 $("#overview").classList.toggle("active",!local);
 $("#local").classList.toggle("active",local);
 $("#list").querySelectorAll("button").forEach((row,i)=>{
   const n=actors[i],p=frame.positions[n];
   row.classList.toggle("selected",n===selected);
   row.lastChild.textContent="("+p.x+", "+p.y+")";
 });
 const last=frame.last_view?.[selected];
 const inspect=$("#inspect");
 inspect.replaceChildren(node("strong",label(selected)),document.createTextNode(last?
   tag(last[0])+(last[1]?" 已确认收到":" 已生成，未确认"):"尚未请求观察"));
 if(last && (last[0]!==current||!local)){
   const go=node("button","查看");go.style.padding="0 6px";go.onclick=()=>{local=true;seek(last[0]);};inspect.append(go);
 }
 $("#nothing").hidden=!local||!!frame.views[selected];
 $("#nothing").textContent=label(selected)+" 在这一步没有请求观察";
 $("#step").textContent=tag(current);$("#dims").textContent=data.width+" × "+data.height;
 $("#colors").replaceChildren();
 const states=[...new Set(local?(frame.views[selected]?.cells||[]).map(c=>c.state):frame.cells)].sort((a,b)=>a-b);
 states.forEach(n=>{
   const c=node("span"),s=node("b");s.style.background=paint(n);c.append(s,String(n));$("#colors").append(c);
 });
 syncTime();log();draw();
}
function syncTime(){
 $("#mode").textContent=live?"实时":"回看";$("#mode").classList.toggle("past",!live);
 $("#live").disabled=live;$("#prev").disabled=current<=data.first;$("#next").disabled=current>=latest;
 const range=$("#range");range.min=data.first;range.max=Math.max(data.first+1,latest);
 range.disabled=latest===data.first;range.value=current;
 range.style.setProperty("--pct",100*(current-data.first)/Math.max(1,latest-data.first)+"%");
 $("#begin").textContent=tag(data.first);$("#end").textContent=tag(latest);
 $("#toggle").innerHTML=icon(live||playing?"pause":"play");
 $("#toggle").title=live?"暂停画面":playing?"暂停回放":"播放历史";
 $("#toggle").setAttribute("aria-label",$("#toggle").title);
}
function status(text,ok){$("#status").textContent=text;$("#status").classList.toggle("ok",ok);}
async function fetchData(at="latest"){
 const version=++seq;
 try {
  const res=await fetch("/watch/frames/"+at,{headers:{Authorization:"Bearer "+key},cache:"no-store"});
  if(seq!==version)return;
  if(res.status===401){key="";sessionStorage.removeItem(storeKey);$("#problem").textContent="请使用观察凭证，探索者令牌不能查看全图。";$("#gate").hidden=false;$("main").hidden=true;$("#guide").disabled=true;status("需要凭证",false);return;}
  if(!res.ok) throw Error("无法读取这一步");
  const next=await res.json();if(seq!==version)return;
  sessionStorage.setItem(storeKey,key);$("#pass").value="";
  $("#gate").hidden=true;$("main").hidden=false;$("#guide").disabled=false;
  const pause=next.pause, banner=$("#pauseReason");
  status(pause?"世界已暂停":next.waiting_for_start?"等待探索者":"已连接",!pause);
  banner.hidden=!pause;
  if(pause){
   const names={work:"规则计算",writes:"候选写入",deliveries:"消息投递",history_frames:"历史帧数"};
   banner.textContent="世界停在第 "+next.now+" 步。第 "+pause.failed_tick+" 步超出"+(names[pause.reason]||"资源")+"上限（"+pause.limit+"）。预约已保留，可继续回看。提高对应上限后重启服务即可重试。";
  }
  if(data && data.revision===next.revision && current===next.tick && data.world===next.world){syncTime();return;}
  data=next;current=data.tick;latest=data.now;frame=data.frames.at(-1);
  $("#title").textContent=(data.width===31&&data.height===19)?"潮汐群岛":(data.width===35&&data.height===23)?"创造工坊":(data.width===81&&data.height===51)?"长原":"世界地图";
  render();
 }catch(err){if(seq===version){status("连接中断",false);if(!data){$("#gate").hidden=false;$("#problem").textContent="无法连接服务，请检查服务是否运行。";}}}
}
async function seek(t,auto=false){
 clearTimeout(timer);
 if(!auto)playing=false;
 live=false;
 const tick=Math.max(data.first,Math.min(latest,t));
 const cached=data.frames.find(f=>f.tick===tick);
 if(cached){
   ++seq;current=tick;frame=cached;data={...data,frames:data.frames.filter(f=>f.tick<=tick)};render();
 }else await fetchData(tick);
 if(playing){
   if(current<latest)timer=setTimeout(()=>seek(current+1,true),550);
   else{playing=false;syncTime();}
 }
}
$("#gate form").onsubmit=e=>{e.preventDefault();key=$("#pass").value.trim();fetchData();};
$("#overview").onclick=()=>{local=false;render();};
$("#local").onclick=()=>{local=true;render();};
$("#filter").onchange=log;
$("#prev").onclick=()=>seek(current-1);$("#next").onclick=()=>seek(current+1);
$("#live").onclick=()=>{clearTimeout(timer);playing=false;live=true;fetchData();};
$("#toggle").onclick=()=>{
 if(live||playing){playing=false;live=false;clearTimeout(timer);++seq;syncTime();}
 else{playing=true;seek(current===latest?Math.max(data.first,current-20):current+1,true);}
};
$("#range").oninput=e=>{
 clearTimeout(timer);playing=live=false;++seq;
 clearTimeout(sliderDelay);sliderDelay=setTimeout(()=>seek(Number(e.target.value)),40);
};
$("#guide").onclick=async()=>{
 const files=$("#files");files.replaceChildren();
 // Playback can stay paused across a handoff. Always distribute the live roster.
 let invitations=data;
 if(data.generation){
   try{
     const res=await fetch("/watch/frames/latest",{headers:{Authorization:"Bearer "+key},cache:"no-store"});
     if(!res.ok)throw Error();
     invitations=await res.json();
   }catch{
     files.append(node("p","无法核对当前一代的邀请，请重新连接后再试。"));
     $("#dialog").showModal();return;
   }
 }
 (invitations.active_actors||actors).forEach(n=>{
   const path=invitations.folder+ (invitations.folder.includes("\\")?"\\":"/")+"join-"+n+".json";
   const item=node("div",null,"file");item.style.setProperty("--c",hue(n));
   const text=node("div");text.append(node("strong",label(n)),node("small",path));
   const copy=node("button","复制路径");copy.onclick=async()=>{
     try{await navigator.clipboard.writeText(path);copy.textContent="已复制";setTimeout(()=>copy.textContent="复制路径",1400);}
     catch{copy.textContent="请手动复制";}
   };
   item.append(avatar(n),text,copy);files.append(item);
 });
 $("#dialog").showModal();
};
$("#close").onclick=()=>$("#dialog").close();
function draw(){
 if(!frame)return;
 const W=canvas.clientWidth,H=canvas.clientHeight,scale=Math.min(devicePixelRatio||1,2);
 if(W<5||H<5)return;
 canvas.width=W*scale;canvas.height=H*scale;ctx.scale(scale,scale);
 const {width:w,height:h}=data;
 const unit=Math.min(70,(W-48)/w,(H-37)/h),ox=(W-w*unit)/2+5,oy=(H-h*unit)/2+2;
 geometry={ox,oy,unit};
 const obs=frame.views[selected],visible=local?new Map((obs?.cells||[]).map(c=>[c.y*w+c.x,c.state])):null;
 const markers=local?(obs?[{actor:selected,position:obs.position},...obs.nearby]:[]):actors.map(actor=>({actor,position:frame.positions[actor]}));
 const box=(x,y,l,k,color,r=0)=>{
    ctx.fillStyle=color;
    if(r>0){ctx.beginPath();ctx.roundRect(x,y,l,k,r);ctx.fill();}
    else ctx.fillRect(x,y,l,k);
 };
 const line=(x,y,X,Y,col)=>{
    ctx.strokeStyle=col;ctx.beginPath();ctx.moveTo(x,y);ctx.lineTo(X,Y);ctx.stroke();
 };
 ctx.font="11px Consolas,monospace";ctx.textAlign="center";ctx.textBaseline="middle";
 const mod=unit<12?5:unit<20?3:2;
 for(let x=0;x<w;x+=mod){ctx.fillStyle="#7a93a7";ctx.fillText(x,ox+(x+.5)*unit,oy-11);}
 for(let y=0;y<h;y+=mod){ctx.fillStyle="#7a93a7";ctx.fillText(y,ox-15,oy+(y+.5)*unit);}
 const gap=unit>12?1:.4;
 for(let y=0;y<h;y++)for(let x=0;x<w;x++){
    const i=y*w+x,s=local?visible.get(i):frame.cells[i],X=ox+x*unit,Y=oy+y*unit;
    ctx.save();ctx.translate(X,Y);ctx.scale(unit,unit);
    const edge=gap/unit;
    const z=(x*9983+y*7879+x*y*1129)%71;
    const fill=s==null?"#111e29":s===0?["#172c3b","#172e40","#152b3d","#1b3243"][z%4]:paint(s);
    box(edge/2,edge/2,1-edge,1-edge,fill,.085);
    if(s===0&&unit>9){
      if(z%4===0){box(.19,.44,.3,.05,"#365469");box(.46,.54,.27,.05,"#365469");}
      else if(z%5===0)box(.47,.47,.065,.065,"#3d596c");
    }else if(s!=null&&unit>9) {
      box(.07,.06,.86,.07,"#ffffff24",.02);
      box(.07,.79,.86,.15,"#050f2240",.03);
      if(s===4) {
        box(.03,.03,.94,.90,["#60dfba27","#417c932b","#153e522f","#2a929020"][z%4],.05);
        const u=.21+(z%4)*.09;
        box(u,.5,.08,.11,"#185d60");box(u+.12,.35,.08,.19,"#76d5ae");box(u+.24,.44,.08,.13,"#72c2a7");
      }
      if(s===7){
        box(.22,.40,.53,.34,"#29364e");box(.29,.27,.36,.37,"#687598");box(.32,.28,.29,.1,"#8e9ebc");
      }
      if(s===9||s===13||s===2) {
        ctx.shadowBlur=s===2?0:unit*.7;ctx.shadowColor=fill;
        ctx.translate(.5,.49);ctx.rotate(Math.PI/4);
        box(-.23,-.23,.46,.46,s===9?"#fff3bd":s===2?"#98b7ff":"#e2d7ff",.04);
        if(s!==9)box(-.12,-.12,.24,.24,s===2?"#536bc0":"#9252da");
      }
    }
    ctx.restore();
 }
 const v=over&&over.x<w&&over.y<h?over:null;
 if(v) {
   const i=v.y*w+v.x,state=local?visible.get(i):frame.cells[i];
   $("#coords").textContent="("+v.x+", "+v.y+") · "+(state==null?"未知":"状态 "+state);
   ctx.strokeStyle="#caf9ed";ctx.lineWidth=1.5;ctx.strokeRect(ox+v.x*unit,oy+v.y*unit,unit,unit);
 }else $("#coords").textContent=local?"观察记录":"X / Y";
 const occupied={};
 markers.sort((a,b)=>Number(a.actor===selected)-Number(b.actor===selected));
 for(const m of markers){
   const {x,y}=m.position,n=m.actor,color=hue(n),k=x+","+y;
   const shift=occupied[k]||0;occupied[k]=shift+1;
   const X=ox+(x+.5)*unit+shift*6,Y=oy+(y+.5)*unit;
   const active=n===selected,d=Math.min(14,Math.max(7,unit*.5));
   ctx.save();ctx.translate(X,Y);
   if(active){
     ctx.lineWidth=1.5;ctx.strokeStyle=color;ctx.setLineDash([5,3]);ctx.beginPath();ctx.arc(0,0,d+5,0,Math.PI*2);ctx.stroke();ctx.setLineDash([]);
     ctx.shadowColor=color;ctx.shadowBlur=14;
   }
   box(-d,-d,d*2,d*2,"#081925",d*.52);ctx.shadowBlur=0;
   box(-.75*d,-.68*d,d*1.5,d*1.36,color,d*.35);
   box(-.53*d,-.31*d,d*1.06,.62*d,"#102431",d*.14);
   box(-.34*d,-.15*d,d*.18,d*.28,color);box(.16*d,-.15*d,d*.18,d*.28,color);
   if(unit>=15||active){
     ctx.font="600 12px Segoe UI,sans-serif";
     const width=ctx.measureText(label(n)).width+18;
     const up=Y>45?-d-30:d+8;
     const left=Math.max(0,Math.min(W-width,X-width*.5))-X;
     box(left,up,width,21,"#081722ed",6);ctx.fillStyle=color;ctx.fillText(label(n),left+width/2,up+10);
   }
   ctx.restore();
 }
 ctx.lineWidth=1.2;
 for(const a of [0,1])for(const b of [0,1]){
    const x=ox+w*unit*a+(a?3:-3),y=oy+h*unit*b+(b?3:-3);
    line(x,y,x+(a?-8:8),y,"#728d9d");line(x,y,x,y+(b?-8:8),"#728d9d");
 }
}
canvas.onpointermove=e=>{
 if(!geometry)return;
 const {ox,oy,unit}=geometry;
 const x=Math.floor((e.offsetX-ox)/unit),y=Math.floor((e.offsetY-oy)/unit);
 if(over?.x===x&&over?.y===y)return;
 over=x>=0&&y>=0?{x,y}:null;draw();
};
canvas.onpointerleave=()=>{over=null;draw();};
canvas.onclick=()=>{
 if(!over||local)return;
 const name=actors.find(n=>frame.positions[n].x===over.x&&frame.positions[n].y===over.y);
 if(name)choose(name);
};
new ResizeObserver(draw).observe(canvas);
if(key)fetchData();
else{$("#gate").hidden=false;status("需要凭证",false);}
setInterval(()=>{if(live && key && !document.hidden)fetchData();},1500);
