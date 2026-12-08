// 기준별 과거 기록을 수동으로 조회하고 차트·표에서 같은 날짜의 근거를 연다.
import {useEffect,useMemo,useRef,useState} from 'react';
import type {ProjectProgress} from '../contracts';
import DailyProgressChart from '../components/charts/DailyProgressChart';
import {progressOriginName} from '../components/charts/dailyProgress';
import Dialog from '../components/Dialog';
import type {KnowledgeApi} from './api';
import type {HistoryPoint,Json,ProjectHistory,ProjectProgressView} from './contracts';
import {historyChartPoints,historyChartRecords,rangeDays} from './historyChart';
const localToday=()=>new Intl.DateTimeFormat('en-CA').format(new Date());
function rangeFor(days:number,end:string){const d=new Date(end+'T00:00:00Z');d.setUTCDate(d.getUTCDate()-days+1);return {from:d.toISOString().slice(0,10),through:end};}
interface HistoryRead {key:string;projectId:string;basis:string;range:{from:string;through:string};history:ProjectHistory}
type HistoryProps={api:KnowledgeApi;project:ProjectProgress;refreshVersion:number;today?:string}
 &({unified:true;progress?:never;refreshing?:never;onRefresh?:never}
 |{unified?:false;progress:ProjectProgressView;refreshing?:boolean;onRefresh:()=>void});
const versionName=(version:number)=>version===0?'기준 미기록':'기준 v'+version;
const countSummary=(point:HistoryPoint)=>point.counts
 ?(point.counts.verified+point.counts.reportedComplete)+' / '+point.counts.total
 :'범위 불완전';
function sameHistoryRecord(left:HistoryPoint,right:HistoryPoint){
 return left.basisVersion===right.basisVersion&&left.capturedAt===right.capturedAt
  &&left.origin===right.origin&&left.approvedCurrent===right.approvedCurrent&&left.coverage===right.coverage
  &&left.trackingBasis===right.trackingBasis&&left.sourceCapturedAt===right.sourceCapturedAt
  &&JSON.stringify(left.counts)===JSON.stringify(right.counts)&&JSON.stringify(left.sourceSpans)===JSON.stringify(right.sourceSpans);
}
export default function KnowledgeHistory({api,project,progress,unified,refreshVersion,refreshing,onRefresh,today}:HistoryProps){
 const initialBasis=progress?.basis?.kind==='legacy'?progress.bases.find(b=>b.kind!=='legacy')??progress.basis:progress?.basis;
 const initialDays=unified||(initialBasis&&initialBasis.kind!=='legacy')?30:7;
 const [selectedBasis,setBasis]=useState(initialBasis?.basisId??'legacy');
 const [selectedVersion,setVersion]=useState(initialBasis?.version??0);
 const [period,setPeriod]=useState(String(initialDays));
 const [range,setRange]=useState(()=>rangeFor(initialDays,today??localToday()));
 const [draftRange,setDraftRange]=useState(()=>rangeFor(initialDays,today??localToday()));
 const [manual,setManual]=useState(0);
 const [error,setError]=useState('');
 const [day,setDay]=useState<{date:string;point?:HistoryPoint;opener:HTMLElement|null}|null>(null);
 const [source,setSource]=useState<{text?:string;error?:string}>({});
 const sourceRequest=useRef(0);
 const [read,setRead]=useState<{ready?:HistoryRead;error?:{key:string;message:string};pending?:string}>({});
 const end=useMemo(()=>today??localToday(),[today,refreshVersion]);
 const {from,through}=period==='custom'?range:rangeFor(Number(period),end);
 const projectId=project.id;
 const managed=project.progressMode==='managed';
 const basis=unified?(managed?project.progressBasisId:'legacy'):selectedBasis;
 const version=unified?(managed?project.progressBasisVersion??0:0):selectedVersion;
 const key=JSON.stringify([projectId,basis,from,through,refreshVersion,manual]);
 useEffect(()=>{
  if(!basis)return;
  let active=true;
  setRead(old=>({ready:old.ready,pending:key}));
  void api.history(projectId,basis,from,through).then(
   history=>{if(active)setRead({ready:{key,projectId,basis,range:{from,through},history}});},
   failure=>{if(active)setRead(old=>({ready:old.ready,error:{key,message:String(failure).replace(/^Error: /,'')}}));},
  );
  return()=>{active=false;};
 },[api,key,projectId,basis,from,through]);
 const displayed=read.ready?.projectId===projectId&&read.ready.basis===basis?read.ready:undefined;
 const failed=read.error?.key===key?read.error:undefined;
 const loading=Boolean(basis&&!failed&&(read.pending===key||displayed?.key!==key));
 const history=displayed?.history;
 const selected=progress?.bases.find(b=>b.basisId===basis);
 const name=basis==='legacy'?'이전 집계 (기준 미기록)':selected?.name??project.trackingBasis??basis??'진행 기준 미연결';
 const points=useMemo(()=>history?historyChartPoints(history,version,name,unified):[],[history,version,name,unified]);
 const versions=useMemo(()=>[...new Set([version,...(history?.points.map(p=>p.basisVersion)??[]),...(selected?.versions??[]),...(selected?[selected.version]:[])])].sort((a,b)=>b-a),[history,selected,version]);
 const shownRange=displayed?.range;
 const days=shownRange?rangeDays(shownRange.from,shownRange.through):null;
 const shownDates=shownRange?`${shownRange.from} ~ ${shownRange.through}`:null;
 const requestedDates=`${from} ~ ${through}`;
 function resetSource(){sourceRequest.current++;setSource({});}
 function selectDate(date:string,override?:HistoryPoint){
  resetSource();
  const record=history&&(unified
   ?historyChartRecords(history,version,true).find(point=>point.date===date)
   :history.points.find(point=>point.date===date&&point.basisVersion===version));
  setDay({date,point:override??record,opener:document.activeElement instanceof HTMLElement?document.activeElement:null});
 }
 async function openSource(span:HistoryPoint['sourceSpans'][number]){
  const request=++sourceRequest.current;
  setSource({});
  try{
   const result=await api.read(span.versionId,'lines' in span.locator?span.locator.lines.start:1,200);
   if(request===sourceRequest.current)setSource({text:result.text});
  }catch(failure){
   if(request===sourceRequest.current)setSource({error:String(failure)});
  }
 }
 const work=(history?.workEntries??[]).filter(v=>v&&typeof v==='object'&&!Array.isArray(v)&&(v.workDate===day?.date||v.effectiveDate===day?.date)) as Record<string,Json>[];
 const primary=unified&&day&&history?historyChartRecords(history,version,true).find(point=>point.date===day.date):undefined;
 const alternatives=unified&&day?(history?.comparisons??history?.points??[]).filter(
  point=>point.date===day.date&&(!primary||!sameHistoryRecord(point,primary)),
 ):[];
 const periodSelect=<label>기간<select aria-label="기준별 차트 기간" value={period} onChange={e=>{
  const nextPeriod=e.target.value;
  const next=nextPeriod==='custom'?{from,through}:rangeFor(Number(nextPeriod),end);
  setPeriod(nextPeriod);setRange(next);setDraftRange(next);setError('');
 }}><option value="7">최근 7일</option><option value="30">최근 30일</option><option value="custom">사용자 기간</option></select></label>;
 const customRange=period==='custom'&&<form className="history-filters" onSubmit={e=>{
  e.preventDefault();
  if(!rangeDays(draftRange.from,draftRange.through)){
   setError('과거 조회 기간은 올바른 날짜로 최대 366일까지 선택해 주세요.');
   return;
  }
  setError('');setRange(draftRange);setManual(n=>n+1);
 }}>
  <label>시작일<input aria-label="과거 조회 시작일" type="date" value={draftRange.from} onChange={e=>setDraftRange({...draftRange,from:e.target.value})}/></label>
  <label>종료일<input aria-label="과거 조회 종료일" type="date" value={draftRange.through} onChange={e=>setDraftRange({...draftRange,through:e.target.value})}/></label>
  <button type="submit" className="subtle-button">기간 조회</button><span className="small">한 번에 최대 366일</span>
 </form>;
 if(!basis)return <p className="alert error" role="alert">프로젝트의 현재 집계 기준을 확인할 수 없습니다.</p>;
 return <div className="knowledge-history">
  {unified?<details className="source-path"><summary>기간 변경</summary><div className="history-filters">{periodSelect}</div>{customRange}</details>:<>
   <div className="history-filters">
   <label>진행 기준<select aria-label="차트 진행 기준" value={basis} onChange={e=>{const next=e.target.value;setBasis(next);setVersion(progress.bases.find(b=>b.basisId===next)?.version??0);}}><option value="legacy">이전 집계 (기준 미기록)</option>{progress.bases.map(b=><option key={b.basisId} value={b.basisId}>{b.name}</option>)}</select></label>
   <label>기준 버전<select aria-label="차트 기준 버전" value={version} onChange={e=>setVersion(Number(e.target.value))}>{versions.map(v=><option key={v} value={v}>{v===0?'기준 미기록':'v'+v}</option>)}</select></label>
    {periodSelect}
    <button type="button" className="subtle-button" aria-label="기준별 차트 새로고침" disabled={refreshing} onClick={onRefresh}>새로고침</button>
   </div>
   {customRange}
   <p className="small">{name} · {version===0?'집계 기준 미기록':'선택 버전 v'+version}{selected&&selected.version!==version?' · 현재 기준은 v'+selected.version:''}</p>
  </>}
  {error&&<p className="alert error" role="alert">{error}</p>}
  {failed&&<div className="history-error"><p role="alert">{shownDates&&shownDates+' 표시 중 · '}진행 이력을 불러오지 못했습니다. {failed.message}</p><button type="button" className="subtle-button" onClick={()=>setManual(n=>n+1)}>다시 조회</button></div>}
  <p className="daily-request-status" role={loading?'status':undefined}>
   {loading?(shownDates?`${shownDates} 표시 중 · ${shownDates===requestedDates?'새로고침 중':`${requestedDates} 불러오는 중`}`:'진행 이력을 불러오는 중입니다.'):shownDates}
  </p>
  {shownRange&&days
   ?<DailyProgressChart key={basis} points={points} days={days} today={shownRange.through} projectName={project.name} provenance onSelectDate={selectDate}/>
   :<div className="daily-chart-placeholder"/>}
  {!unified&&history?.comparisons&&history.comparisons.length>history.points.length&&<details className="source-path">
   <summary>원래 관측과 다른 기록 비교</summary>
   {history.comparisons.filter(point=>point.basisVersion===version).map((point,i)=><p key={i}>
    <button type="button" className="text-button" onClick={()=>selectDate(point.date,point)}>{point.date} · {progressOriginName(point)} · {countSummary(point)}</button>
   </p>)}
  </details>}
  {day&&<Dialog title={day.date+' 업무와 근거'} wide returnFocus={day.opener} onClose={()=>{resetSource();setDay(null);}}>
   <p>{day.point?`${progressOriginName(day.point)} · ${versionName(day.point.basisVersion)}`:'해당 날짜에 수치 기록이 없습니다.'}</p>
   {unified&&day.point&&<p>{day.point.trackingBasis??name}{day.point.sourceCapturedAt&&' · 자료 기준 '+day.point.sourceCapturedAt}</p>}
   {day.point?.counts&&<p>전체 {day.point.counts.total} · 검증 {day.point.counts.verified} · 미검증 완료 보고 {day.point.counts.reportedComplete} · 진행 중 {day.point.counts.inProgress??'미기록'}</p>}
   {work.map((entry,i)=><p key={i}>{String((entry.proposedChanges as Record<string,Json>)?.text??'업무 기록')}</p>)}
   {!work.length&&<p className="small">해당 날짜에 승인한 업무 본문은 없습니다.</p>}
   {day.point?.sourceSpans.map((span,i)=><div className="source-path" key={i}>
    <p>버전 {span.versionId} · SHA-256 {span.sha256}</p>
    <button type="button" className="subtle-button" onClick={()=>void openSource(span)}>원문 근거 보기</button>
   </div>)}
   {!day.point?.sourceSpans.length&&<p className="small">원문 구간 근거는 기록되지 않았습니다.</p>}
   {source.error&&<p className="alert error" role="alert">{source.error}</p>}
   {source.text&&<><p className="small">참조한 불변 캐시 원문의 구간입니다.</p><pre className="document-reader" tabIndex={0}>{source.text}</pre></>}
   {alternatives.length>0&&<div className="source-path" aria-label="같은 날짜의 다른 기록">
    <p>같은 날짜의 다른 기록</p>
    {(primary?[primary,...alternatives]:alternatives).map((point,i)=><p key={i}><button type="button" className="text-button"
     aria-pressed={Boolean(day.point&&sameHistoryRecord(point,day.point))} onClick={()=>{
     resetSource();setDay({...day,point});
    }}>{point===primary&&'차트 표시 · '}{versionName(point.basisVersion)} · {progressOriginName(point)} · {countSummary(point)}</button></p>)}
   </div>}
  </Dialog>}
 </div>;
}
