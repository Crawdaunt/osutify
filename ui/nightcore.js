// osu! timing points are in source milliseconds, including after a seek or rate change.
function parseTiming(text){
  const block=text.split(/^\[TimingPoints\][ \t]*\r?$/mi)[1]?.split(/^\[/m,1)[0]
  if(!block)return []
  const points=[]
  for(const line of block.split('\n')){
    const [start,beat,meter,,,,base]=line.split(',').map(Number)
    if(base===0 || !Number.isFinite(start) || !(beat>=60 && beat<=6000))continue
    points.push({start,beat,meter:Number.isInteger(meter)&&meter>0?meter:4})
  }
  return points.sort((a,b)=>a.start-b.start)
}

function nextHit(points,at){
  // A new red line starts its own measure. Ignore inherited slider velocities.
  let lo=0,hi=points.length
  while(lo<hi){
    const mid=(lo+hi)>>1
    if(points[mid].start<=at)lo=mid+1
    else hi=mid
  }
  let i=Math.max(0,lo-1)
  if(!points[i])return
  const p=points[i]
  let index=Math.max(0,Math.ceil((at-p.start)/p.beat))
  let time=p.start+index*p.beat
  if(points[i+1]?.start<=time){
    time=points[++i].start
    index=0
  }
  const meter=points[i].meter
  return {time,kick:(index%meter)%2===0,crash:index%(4*meter)===0}
}

function createNightcore(audio,toggle){
  let active=false,source,points=[],context,out,noise,timer,cursor=0,load
  toggle.checked=localStorage.ncDrums!=='off'

  function setup(){
    if(context)return
    context=new AudioContext()
    const rate=context.sampleRate
    noise=context.createBuffer(1,Math.ceil(rate*.65),rate)
    const data=noise.getChannelData(0)
    for(let i=0;i<data.length;i++)data[i]=Math.random()*2-1
  }
  function drum(when,kind){
    const kick=kind==='kick',crash=kind==='crash'
    const gain=context.createGain()
    const duration=kick ? .17 : crash ? .55 : .12
    gain.gain.setValueAtTime(kick ? .26 : crash ? .068 : .13,when)
    gain.gain.exponentialRampToValueAtTime(.0001,when+duration)
    gain.connect(out)
    if(kick){
      const osc=context.createOscillator()
      osc.frequency.setValueAtTime(165,when)
      osc.frequency.exponentialRampToValueAtTime(51,when+.06)
      osc.connect(gain)
      osc.start(when)
      osc.stop(when+duration)
    }else{
      const src=context.createBufferSource()
      src.buffer=noise
      const filter=context.createBiquadFilter()
      filter.type=crash?'highpass':'bandpass'
      filter.frequency.value=crash?6400:1700
      src.connect(filter).connect(gain)
      src.start(when,0,duration)
    }
  }
  function schedule(){
    const now=audio.currentTime*1000
    const until=now+100*audio.playbackRate
    cursor=Math.max(now-12,cursor)
    for(let count=0;count<6;count++){
      const hit=nextHit(points,cursor)
      if(!hit||hit.time>until)break
      const when=context.currentTime+Math.max(0,(hit.time-now)/(1000*audio.playbackRate))
      drum(when,hit.kick?'kick':'clap')
      if(hit.crash)drum(when,'crash')
      cursor=hit.time+1
    }
  }
  function stop(){
    clearInterval(timer)
    out?.disconnect()
    out=null
  }
  function volume(){
    if(out)out.gain.value=audio.muted?0:audio.volume
  }
  function sync(){
    stop()
    if(!points.length||!active||!toggle.checked||audio.paused||audio.seeking||audio.readyState<3)return
    setup()
    context.resume()
    out=context.createGain()
    out.connect(context.destination)
    volume()
    cursor=audio.currentTime*1000-12
    schedule()
    timer=setInterval(schedule,35)
  }
  async function refresh(){
    load?.abort()
    stop()
    if(!active||!toggle.checked||!source)return
    if(points.length)return sync()
    load=new AbortController()
    const {signal}=load
    try{
      const response=await fetch(source,{signal})
      if(!response.ok||Number(response.headers.get('content-length'))>8388608)return
      const text=await response.text()
      if(signal.aborted)return
      points=parseTiming(text)
      sync()
    }catch{ /* Preview or missing timing file: the pitch change still works. */ }
  }
  for(const event of ['pause','waiting','seeking','emptied','ended'])audio.addEventListener(event,stop)
  for(const event of ['playing','seeked','ratechange'])audio.addEventListener(event,sync)
  audio.addEventListener('volumechange',volume)
  toggle.onchange=()=>{
    localStorage.ncDrums=toggle.checked?'on':'off'
    refresh()
  }
  return {
    track(map){
      if(source===map)return
      source=map
      points=[]
      refresh()
    },
    enable(on){active=on;refresh()},
    get timingCount(){return points.length}
  }
}
if(typeof module!=='undefined')module.exports={parseTiming,nextHit}
