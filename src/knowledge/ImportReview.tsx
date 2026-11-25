// 근거 후보의 검토·선택·반영을 분리하고 실패한 편집 내용을 보존한다.
import {useEffect,useRef,useState} from 'react';
import type {KnowledgeApi} from './api';
import type {Counts,ImportCandidate,ImportPreview,Json,ProgressBasis,SourceRefreshApplication,SourceRefreshPreview,SourceSpan,TaskState} from './contracts';
import {basisCounts,taskStateLabels} from './progressCounts';
const names:Record<string,string>={workEntry:'업무 기록',historicalSnapshot:'과거 진행 수치',currentTaskUpdate:'현재 작업 상태',basisDefinition:'진행 기준',projectLink:'문서 연결'};
const modes:Record<string,string[]>={history:['workEntry','historicalSnapshot'],current:['currentTaskUpdate'],basis:['basisDefinition'],links:['projectLink']};
type Edit={text:string;date:string;reason:string;open:boolean};
function changes(c:ImportCandidate):Record<string,Json>{return c.proposedChanges&&typeof c.proposedChanges==='object'&&!Array.isArray(c.proposedChanges)?c.proposedChanges:{};}
type ReviewProps={
 api:KnowledgeApi;
 preview:ImportPreview;
 onApplied:()=>void;
 onPreviewUpdated?:(preview:ImportPreview)=>void;
 recheckSources?:boolean;
 initialMode?:'current'|'history';
 basis?:ProgressBasis;
 sourcePaths?:ReadonlyMap<string,string>;
 onReadSource?:(span:SourceSpan,opener:HTMLElement)=>void;
};
function candidateState(state:Json|undefined):TaskState|undefined{
 return typeof state==='string'&&Object.prototype.hasOwnProperty.call(taskStateLabels,state)?state as TaskState:undefined;
}
function completion(basis:ProgressBasis){
 const counts=basisCounts(basis);
 return String(counts.verified+counts.reportedComplete)+' / '+counts.total;
}
function pending(counts:Counts){
 return counts.total-counts.verified-counts.reportedComplete-counts.inProgress-counts.blocked;
}
function sourceLocation(span:SourceSpan){
 return 'lines' in span.locator?`${span.locator.lines.start}~${span.locator.lines.end}행`:span.locator.jsonPointer;
}
const sourceIssues=new Map([
 ['reviewed_source_unavailable','공식 원문을 비교할 수 없습니다. 문서 수집 상태와 최신 버전을 확인해 주세요.'],
 ['reviewed_source_structure_changed','원문의 작업 정의나 구조가 달라졌습니다. 진행 기준에서 변경 사항을 검토해 주세요.'],
 ['reviewed_source_candidate_conflict','제외되었거나 변경된 상태 후보를 다시 검토해 주세요.'],
 ['reviewed_source_task_conflict','현재 작업 상태와 원문 변경이 충돌합니다. 최신 진행 기준과 원문을 대조해 주세요.'],
 ['reviewed_source_version_conflict','검토한 뒤 원문이 변경됐습니다. 최신 문서를 선택해 정형 분석을 다시 실행해 주세요.'],
 ['reviewed_source_incomplete_approval','설명이 달라진 모든 작업을 확인하고 승인해 주세요.'],
 ['reviewed_source_not_available','원문 버전을 반영할 수 없습니다. 문서 수집 상태를 확인해 주세요.'],
 ['reviewed_source_binding_conflict','진행 기준의 원문 연결이 변경됐습니다. 정형 분석을 다시 실행해 주세요.'],
]);
function sourceIssueMessage(message:string){
 const code=message.match(/^reviewed_source_[a-z_]+/)?.[0];
 if(!code)return undefined;
 const translation=sourceIssues.get(code);
 return translation?translation+message.slice(code.length):undefined;
}
function applyError(e:unknown){
 const message=String(e);
 return sourceIssueMessage(message.replace(/^Error: /,''))??(/conflict/i.test(message)?'자료나 진행 기준이 변경됐습니다. 다시 검토해 주세요. '+message:message);
}
export default function ImportReview({api,preview,onApplied,initialMode='history',basis,sourcePaths,onReadSource,onPreviewUpdated,recheckSources=false}:ReviewProps){
 const [current,setCurrent]=useState(preview),[mode,setMode]=useState<string>(initialMode),[selected,setSelected]=useState<string[]>([]),[edits,setEdits]=useState<Record<string,Edit>>({}),[error,setError]=useState(''),[busy,setBusy]=useState<'review'|'apply'|'source'|null>(null),[notice,setNotice]=useState(''),[correction,setCorrection]=useState(false);
 const [approvals,setApprovals]=useState<{token:string;taskIds:string[]}>();
 const [previewStale,setPreviewStale]=useState(false);
 const key=useRef<string|null>(null),sourceKey=useRef<{token:string;id:string}|null>(null),basisIds=useRef<Record<string,string>>({});
 useEffect(()=>{setCurrent(preview);setPreviewStale(false);},[preview]);
 function updatePreview(next:ImportPreview){setCurrent(next);setPreviewStale(false);onPreviewUpdated?.(next);}
 function edit(c:ImportCandidate){setEdits(old=>({...old,[c.candidateId]:old[c.candidateId]??{text:String(changes(c).text??''),date:c.workDate??c.effectiveDate??'',reason:'',open:true}}));}
 function update(id:string,patch:Partial<Edit>){setEdits(old=>({...old,[id]:{...old[id],...patch}}));}
 async function review(c:ImportCandidate,state:'accepted'|'rejected'){
  setBusy('review');setError('');try{
   const draft=edits[c.candidateId];let edited:Record<string,unknown>|null=null;
   if(draft?.open&&(draft.text!==String(changes(c).text??'')||draft.date!==(c.workDate??c.effectiveDate??''))){edited={...(c.kind==='workEntry'?{workDate:draft.date,proposedChanges:{...changes(c),text:draft.text}}:{effectiveDate:draft.date})};if(!draft.reason.trim())throw Error('수정 이유를 입력해 주세요.');}
   if(c.kind==='basisDefinition'&&!changes(c).basisId){basisIds.current[c.candidateId]??=crypto.randomUUID();edited={proposedChanges:{...changes(c),basisId:basisIds.current[c.candidateId],version:1}};}
   const result=await api.execute<ImportPreview>('review_import_candidate',{jobId:current.jobId,candidateId:c.candidateId,reviewState:state,edited,reason:draft?.reason||'선택한 원문 근거를 확인했습니다.',expectedProjectRevision:current.expectedProjectRevision});updatePreview(result);key.current=null;
  }catch(e){setError(String(e));}finally{setBusy(null);}
 }
 const allowed=current.candidates.filter(c=>!c.applied&&modes[mode].includes(c.kind));
 const taskStates=new Map<string,TaskState>();
 if(mode==='current'&&basis)for(const candidate of allowed){
  if(!selected.includes(candidate.candidateId)||candidate.reviewState!=='accepted')continue;
  const change=changes(candidate);
  const task=basis.tasks.find(t=>t.taskId===change.taskId&&t.revision===change.expectedTaskRevision);
  const state=candidateState(change.state);
  if(task&&state)taskStates.set(task.taskId,state);
 }
 const projected=basis&&taskStates.size===selected.length&&taskStates.size>0?{
  ...basis,tasks:basis.tasks.map(task=>({...task,state:taskStates.get(task.taskId)??task.state})),
 }:undefined;
 const canApply=!previewStale&&selected.length>0&&selected.every(id=>allowed.some(c=>c.candidateId===id&&c.reviewState==='accepted'))&&!current.conflicts.length;
 const recheckCurrentSources=recheckSources&&mode==='current';
 const source=mode==='current'?current.sourceRefresh:undefined;
 const reviewRows=source?.rows.filter(row=>row.requiresApproval)??[];
 const approvedTaskIds=approvals?.token===source?.token?approvals?.taskIds??[]:[];
 const canApplySource=Boolean(source)&&!previewStale&&!current.conflicts.length&&reviewRows.every(row=>approvedTaskIds.includes(row.taskId));
 function approveSourceRow(token:string,taskId:string,checked:boolean){
  setApprovals(previous=>{
   const taskIds=previous?.token===token?previous.taskIds:[];
   return {token,taskIds:checked?[...taskIds,taskId]:taskIds.filter(id=>id!==taskId)};
  });
  sourceKey.current=null;
 }
 async function reloadPreview(afterApply=false){
  try{
   updatePreview(await api.preview(current.jobId));
   setError('');
  }catch(e){
   setPreviewStale(true);
   setError((afterApply?'반영했습니다. ':'')+'미리보기를 다시 읽지 못했습니다. '+String(e));
  }
 }
 async function retryPreview(){
  if(busy)return;
  setBusy('review');
  await reloadPreview();
  setBusy(null);
 }
 async function apply(wholeSource?:SourceRefreshPreview){
  if(busy||(wholeSource?!canApplySource:!canApply))return;
  setBusy(wholeSource?'source':'apply');
  setError('');
  setNotice('');
  const candidateIds=wholeSource?.candidateIds??selected;
  let idempotencyKey:string;
  if(wholeSource){
   if(sourceKey.current?.token!==wholeSource.token)sourceKey.current={token:wholeSource.token,id:crypto.randomUUID()};
   idempotencyKey=sourceKey.current.id;
  }else{
   key.current??=crypto.randomUUID();
   idempotencyKey=key.current;
  }
  try{
   const result=await api.execute<{sourceRefresh?:SourceRefreshApplication}>('apply_import',{selection:{
    jobId:current.jobId,candidateIds,expectedProjectRevision:current.expectedProjectRevision,idempotencyKey,
    ...(wholeSource?{mode:'current',correction:false,sourceRefresh:{token:wholeSource.token,approvedDescriptionTaskIds:reviewRows.map(row=>row.taskId)}}:
     {mode,correction,...(recheckCurrentSources?{recheckSources:true}:{})}),
   }});
   const applied=new Set(candidateIds);
   setCurrent(old=>({...old,sourceRefresh:undefined,candidates:old.candidates.map(candidate=>applied.has(candidate.candidateId)?{...candidate,applied:true}:candidate)}));
   const appliedAt=result?.sourceRefresh?.appliedAt;
   setNotice(wholeSource?'원문 확인됨 · '+wholeSource.currentVersionId+(appliedAt?' · '+new Date(appliedAt).toLocaleString('ko-KR'):''):'선택한 내용을 반영했습니다.');
   setSelected([]);
   setApprovals(undefined);
   key.current=null;
   sourceKey.current=null;
   onApplied();
   await reloadPreview(true);
  }catch(e){
   setError(applyError(e));
   if(wholeSource&&/conflict/i.test(String(e)))setPreviewStale(true);
  }finally{
   setBusy(null);
  }
 }
 return <div className="import-review">
  <div className="knowledge-toolbar"><label>반영 대상 <select aria-label="반영 대상" disabled={Boolean(busy)} value={mode} onChange={e=>{setMode(e.target.value);setSelected([]);key.current=null;}}><option value="history">과거 업무·진행 수치</option><option value="current">현재 작업 상태</option><option value="basis">진행 기준 생성</option><option value="links">문서 연결</option></select></label><span className="small">요청 {current.jobId}</span></div>
  <p className="small">{mode==='history'?'과거 기록을 가져옵니다. 현재 체크리스트 상태는 유지됩니다.':source?'작업 상태와 연결할 원문 버전을 확인해 주세요.':mode==='current'?'선택한 현재 작업 상태를 변경합니다. 기준과 작업 버전을 확인해 주세요.':'선택한 기준 또는 문서 연결을 반영합니다.'}</p>
  {mode==='current'&&basis&&<div className="knowledge-status">
   <strong>{basis.name} · 버전 {basis.version}</strong>
   {projected&&<p>선택 반영 시 <span>{completion(basis)} → {completion(projected)}</span></p>}
  </div>}
  {(busy==='source'||(busy==='apply'&&recheckCurrentSources))&&<p className="knowledge-status" role="status">원문을 다시 확인하고 있습니다.</p>}
  {previewStale&&<button type="button" className="subtle-button" disabled={Boolean(busy)} onClick={()=>void retryPreview()}>미리보기 다시 읽기</button>}
  {error&&<p className="alert error" role="alert">{error}</p>}{notice&&<p className="knowledge-status" role="status">{notice}</p>}{current.conflicts.length>0&&<p className="warning-text">자료나 진행 기준이 변경되어 재검토가 필요합니다. {current.conflicts.join(', ')}</p>}
  {mode==='current'&&current.sourceRefreshIssue&&<p className="warning-text">원문 버전 반영을 보류했습니다. {sourceIssueMessage(current.sourceRefreshIssue)??current.sourceRefreshIssue}</p>}
  {source&&<section className="document-source-editor">
   <h3>원문 버전 비교</h3>
   <p>{source.documentPath}</p>
   <p className="small">원문 버전 {source.previousVersionId} → {source.currentVersionId}</p>
   <p>완료 보고 <strong>{source.beforeCounts.reportedComplete} / {source.beforeCounts.total} → {source.afterCounts.reportedComplete} / {source.afterCounts.total}</strong></p>
   <p className="small">진행 중 {source.beforeCounts.inProgress} → {source.afterCounts.inProgress} · 미착수 {pending(source.beforeCounts)} → {pending(source.afterCounts)} · 막힘 {source.beforeCounts.blocked} → {source.afterCounts.blocked} · 검증 완료 {source.beforeCounts.verified} → {source.afterCounts.verified}</p>
   {reviewRows.length>0&&<p className="small">설명이 달라진 {reviewRows.length}개 행에서 같은 작업임을 확인해 주세요.</p>}
   {source.rows.map(row=><article className="import-candidate" key={row.taskId}>
    <strong>{row.taskId}</strong> · {taskStateLabels[row.beforeState]} → {taskStateLabels[row.afterState]}
    <div className="knowledge-fields">{([
     ['이전 원문',row.beforeTitle,row.beforeSpan],['최신 원문',row.afterTitle,row.afterSpan],
    ] as const).map(([label,title,span])=><div className="source-path" key={label}>
     <p>{title}</p>
     {onReadSource?<button type="button" className="text-button" onClick={e=>onReadSource(span,e.currentTarget)}>{label} · {sourceLocation(span)} 보기</button>:<p>{label} · {sourceLocation(span)}</p>}
    </div>)}</div>
    {row.requiresApproval&&<label className="candidate-select">
     <input type="checkbox" aria-label={row.taskId+' 설명 변경 승인'} checked={approvedTaskIds.includes(row.taskId)} disabled={Boolean(busy)||previewStale} onChange={e=>approveSourceRow(source.token,row.taskId,e.target.checked)}/>같은 작업의 설명 변경으로 승인
    </label>}
   </article>)}
   <div className="knowledge-actions">
    {reviewRows.length>0&&<span className="small">설명 변경 승인 {approvedTaskIds.length} / {reviewRows.length}</span>}
    <button type="button" className="primary-button" disabled={!canApplySource||Boolean(busy)} onClick={()=>void apply(source)}>{busy==='source'?'원문 다시 확인 및 반영 중':'검토한 원문 버전 반영'}</button>
   </div>
  </section>}
  {allowed.map(c=>{
   const draft=edits[c.candidateId],change=changes(c);
   const task=basis?.tasks.find(task=>task.taskId===change.taskId&&task.revision===change.expectedTaskRevision);
   const state=candidateState(change.state);
   return <article className="import-candidate" key={c.candidateId}>
   <div className="knowledge-toolbar"><label className="candidate-select"><input type="checkbox" aria-label={names[c.kind]+' 후보 선택'} checked={selected.includes(c.candidateId)} disabled={Boolean(busy)||previewStale} onChange={e=>{setSelected(old=>e.target.checked?[...old,c.candidateId]:old.filter(id=>id!==c.candidateId));key.current=null;}}/>{names[c.kind]}</label><span className="status-pill neutral">{c.reviewState==='accepted'?'검토 승인':c.reviewState==='rejected'?'제외':'검토 대기'}</span></div>
   <p>{task?task.taskId+' '+task.title:String(change.text??change.name??change.taskId??'원장 snapshot')}</p><p className="small">업무일 {c.workDate??c.effectiveDate??'미확인'} · 문서 작성일 {c.authoredDate??'미기록'}</p>
   {c.kind==='historicalSnapshot'&&<p className="small">집계 범위 {change.coverage==='complete'?'전체 원장':'불완전'} · 부분 업무 기록은 진행률로 합산하지 않습니다.</p>}
   {c.kind==='currentTaskUpdate'&&<p className="warning-text">
    <span>{task?taskStateLabels[task.state]:'이전 상태 확인 필요'} → {state?taskStateLabels[state]:String(change.state)}</span>
    <small> · 작업 버전 {String(change.expectedTaskRevision)}</small>
   </p>}
   <details className="source-path"><summary>원문 근거 {c.sourceSpans.length}개</summary>{c.sourceSpans.map((s,i)=>{
    const location=sourceLocation(s);
    const path=sourcePaths?.get(s.versionId)??'문서 버전 '+s.versionId;
    return <p key={i}>
     {onReadSource?<button type="button" className="text-button" onClick={e=>onReadSource(s,e.currentTarget)}>{path} · {location} 보기</button>:<span>{path} · {location}</span>}
     <small> · SHA-256 {s.sha256}</small>
    </p>;
   })}</details>
   {draft?.open&&<div className="candidate-editor">{c.kind==='workEntry'&&<label className="field">업무 내용<textarea aria-label="업무 내용" rows={3} value={draft.text} onChange={e=>update(c.candidateId,{text:e.target.value})}/></label>}<div className="knowledge-fields"><label className="field">업무일<input type="date" value={draft.date} onChange={e=>update(c.candidateId,{date:e.target.value})}/></label><label className="field">수정 이유<input value={draft.reason} onChange={e=>update(c.candidateId,{reason:e.target.value})}/></label></div></div>}
   <div className="source-actions"><button type="button" className="subtle-button" disabled={Boolean(busy)||previewStale} onClick={()=>void review(c,'accepted')}>후보 승인</button><button type="button" className="text-button" disabled={Boolean(busy)||previewStale} onClick={()=>void review(c,'rejected')}>{source?.candidateIds.includes(c.candidateId)?'기준 원문 후보 제외':'후보 제외'}</button>{['workEntry','historicalSnapshot'].includes(c.kind)&&<button type="button" className="text-button" onClick={()=>edit(c)}>후보 수정</button>}</div>
  </article>;})}
  {allowed.length===0&&!source&&<p className="small">이 반영 대상에 해당하는 후보가 없습니다. 다른 대상의 후보는 별도로 검토할 수 있습니다.</p>}
  {mode==='history'&&<label className="candidate-select"><input type="checkbox" checked={correction} onChange={e=>{setCorrection(e.target.checked);key.current=null;}}/>과거 수치를 명시적 보정으로 반영</label>}
  {(allowed.length>0||!source)&&<div className="knowledge-actions"><span className="small">선택 {selected.length}개</span><button type="button" className="primary-button" disabled={!canApply||Boolean(busy)} onClick={()=>void apply()}>{busy==='apply'?(recheckCurrentSources?'원문 다시 확인 및 반영 중':'반영 처리 중'):source?'선택 상태 반영':'선택 반영'}</button></div>}
 </div>;
}
