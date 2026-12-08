// 프로젝트의 진행 기준·작업 기록·원문과 검토 가져오기를 탭으로 연결한다.
import {useEffect,useId,useLayoutEffect,useMemo,useRef,useState,type ReactNode} from 'react';
import type {ProjectProgress} from '../contracts';
import Dialog from '../components/Dialog';
import type {KnowledgeApi} from './api';
import type {AnalysisJob,Counts,DocumentVersion,ImportPreview,Json,ProgressBasis,ProjectHistory,ProjectProgressView,ProjectRefreshReview,SourceRefreshApplication,SourceSpan} from './contracts';
import ImportReview from './ImportReview';
import KnowledgeHistory from './KnowledgeHistory';
import {basisCounts,taskStateLabels as labels} from './progressCounts';
const tabs=[['overview','개요'],['checklist','체크리스트'],['work','작업 이력'],['documents','핸드오버·문서'],['import','가져오기']];
const kinds:Record<string,string>={summary:'요약 항목',development:'개발 Task',feature:'기능 항목',acceptance:'최종 검증',legacy:'이전 집계 (기준 미기록)'};
type RefreshCutoverPreview={projectId:string;basisId:string|null;basisName:string;currentCounts:Counts;proposedCounts:Counts;token:string};
const countText=(counts:Counts)=>String(counts.verified+counts.reportedComplete)+' / '+counts.total;
const today=()=>new Intl.DateTimeFormat('en-CA',{timeZone:'Asia/Seoul'}).format(new Date());
function before(date:string,days:number){const d=new Date(date+'T00:00:00Z');d.setUTCDate(d.getUTCDate()-days);return d.toISOString().slice(0,10);}
const errorText=(e:unknown)=>String(e).replace(/^Error: /,'');
type ReadableDocument=Pick<DocumentVersion,'versionId'|'path'|'sha256'>;
type Reader={doc:ReadableDocument;start:number;text:string;totalLines:number;returnFocus:HTMLElement|null};
type AcknowledgeReview={documents:DocumentVersion[];revision:number;returnFocus:HTMLElement};
type ImportBatchSummary={batchId:string;active:boolean;createdAt?:string;sourceBinding?:SourceRefreshApplication};
type BasisEdit={basisId:string;version:number;name:string;kind:ProgressBasis['kind'];lines:string;revision:number;previous?:ProgressBasis;connectSources:boolean};
export default function ProjectKnowledge({api,project,refreshVersion,children,checklistRequest,refreshReview,onRefreshApplied}:{api:KnowledgeApi;project:ProjectProgress;refreshVersion:number;children?:ReactNode;checklistRequest?:{projectId:string};refreshReview?:ProjectRefreshReview&{requestId?:number};onRefreshApplied?:()=>void}){
 const [tab,setTab]=useState('overview'),[activated,setActivated]=useState(false),[selectedBasis,setSelectedBasis]=useState<string>(),[docs,setDocs]=useState<DocumentVersion[]>([]),[page,setPage]=useState(0),[hasMore,setHasMore]=useState(false),[unlinked,setUnlinked]=useState<DocumentVersion[]|null>(null),[selection,setSelection]=useState<string[]>([]),[jobs,setJobs]=useState<AnalysisJob[]>([]),[preview,setPreview]=useState<ImportPreview|null>(null),[reader,setReader]=useState<Reader|null>(null),[editing,setEditing]=useState<BasisEdit|null>(null),[cutover,setCutover]=useState<{basisId:string;revision:number}|null>(null),[error,setError]=useState(''),[loadError,setLoadError]=useState(''),[notice,setNotice]=useState(''),[busy,setBusy]=useState(false),[reload,setReload]=useState(0),[from,setFrom]=useState(()=>before(today(),29)),[through,setThrough]=useState(today),[history,setHistory]=useState<ProjectHistory|null>(null),[batches,setBatches]=useState<ImportBatchSummary[]>([]),[legacyPreview,setLegacyPreview]=useState<{previewHash:string;expectedProjectRevision:number;points:unknown[]}|null>(null);
 const [viewResult,setViewResult]=useState<{view:ProjectProgressView;basisId?:string}>();
 const [showBasisChart,setShowBasisChart]=useState(false);
 const [historyRefresh,setHistoryRefresh]=useState(0);
 const view=viewResult?.view??null;
 const [analysisVersion,setAnalysisVersion]=useState<number>();
 const [reviewOpen,setReviewOpen]=useState(false);
 const [cutoverBasisId,setCutoverBasisId]=useState<string|null>();
 const [refreshCutover,setRefreshCutover]=useState<RefreshCutoverPreview|null>(null);
 const [acknowledgedVersions,setAcknowledgedVersions]=useState<string[]>([]);
 const [acknowledgeReview,setAcknowledgeReview]=useState<AcknowledgeReview>();
 const selectingBasisSources=tab==='documents'&&editing?.connectSources;
 const reviewRequest=refreshReview?.projectId===project.id?refreshReview:undefined;
 const reviewRequested=Boolean(reviewRequest);
 const reviewRequestId=reviewRequest?.requestId;
 const reviewDocuments=useMemo(()=>
  reviewOpen?reviewRequest?.documents.filter(doc=>!acknowledgedVersions.includes(doc.versionId)):undefined,
 [reviewOpen,reviewRequest,acknowledgedVersions]);
 const needsCutover=Boolean(reviewDocuments&&(view?.mode??reviewRequest?.mode)==='legacy');
 const panelId=useId(),generation=useRef(0),documentsReload=useRef(-1),tabRefs=useRef<(HTMLButtonElement|null)[]>([]);
 const loaded=activated||project.progressMode==='managed';
 useLayoutEffect(()=>{
  if(!checklistRequest)return;
  setTab('checklist');
  setActivated(true);
  const button=tabRefs.current[tabs.findIndex(([id])=>id==='checklist')];
  button?.focus({preventScroll:true});
  button?.scrollIntoView?.({block:'nearest'});
 },[checklistRequest]);
 useLayoutEffect(()=>{
  if(!reviewRequested)return;
  setTab('documents');
  setActivated(true);
  setReviewOpen(true);
  setSelection([]);
  setSelectedBasis(undefined);
  setAnalysisVersion(undefined);
  setCutoverBasisId(undefined);
  setRefreshCutover(null);
  setAcknowledgedVersions([]);
  setAcknowledgeReview(undefined);
  const button=tabRefs.current[tabs.findIndex(([id])=>id==='documents')];
  button?.focus({preventScroll:true});
  button?.scrollIntoView?.({block:'nearest'});
 },[reviewRequested,reviewRequestId]);
 useEffect(()=>{if(!loaded)return;let current=true;const id=++generation.current;void Promise.all([api.progress(project.id,selectedBasis),api.documents(project.id),api.jobs(project.id)]).then(([p,d,j])=>{if(!current||id!==generation.current)return;setViewResult({view:p,basisId:selectedBasis});if(documentsReload.current!==reload){setDocs(d.documents);setPage(0);setHasMore(d.documents.length===100);documentsReload.current=reload;}else{setDocs(old=>[...new Map([...d.documents,...old].map(doc=>[doc.versionId,doc])).values()]);}setJobs(j.jobs);setLoadError('');},e=>{if(current&&id===generation.current)setLoadError(errorText(e));});return()=>{current=false;};},[api,project.id,selectedBasis,loaded,refreshVersion,reload]);
 useEffect(()=>{if(tab!=='work'||!loaded)return;let active=true;void Promise.all([api.history(project.id,selectedBasis??view?.basis?.basisId??'legacy',from,through),api.execute<{batches:typeof batches}>('list_import_batches',{projectId:project.id})]).then(([h,b])=>{if(active){setHistory(h);setBatches(b.batches??[]);}},e=>{if(active)setError(errorText(e));});return()=>{active=false;};},[api,project.id,tab,selectedBasis,view?.revision,reload,loaded]);
 const currentBasis=view?.basis??null;
 const visibleDocs=reviewDocuments??docs;
 const groups=useMemo(()=>{
  const map=new Map<string,typeof visibleDocs>();
  for(const doc of visibleDocs){
   const key=reviewDocuments&&doc.isBasisSource?'basis:'+doc.versionId:'sha:'+doc.sha256;
   const matches=map.get(key)??[];
   matches.push(doc);
   map.set(key,matches);
  }
  return [...map.values()];
 },[visibleDocs,reviewDocuments]);
 const selectedDocuments=new Set(groups.map(group=>group[0].versionId));
 const selectedVersions=selection.filter(id=>selectedDocuments.has(id));
 const selectedReferences=reviewDocuments?.filter(doc=>!doc.isBasisSource&&selectedVersions.includes(doc.versionId))??[];
 const bases=view?.bases??[];
 const matchingBases=bases.filter(basis=>{
  const counts=basisCounts(basis);
  return (Object.keys(counts) as (keyof Counts)[]).every(key=>counts[key]===project[key]);
 });
 const cutoverChoice=cutoverBasisId===undefined?(matchingBases.length===1?matchingBases[0].basisId:null):cutoverBasisId;
 const analysisDisabled=busy||!selectedVersions.length||Boolean(reviewDocuments&&
  (needsCutover||!currentBasis||viewResult?.basisId!==selectedBasis));
 const importBasis=preview?.basisId&&view?.revision===preview.expectedProjectRevision?bases.find(b=>b.basisId===preview.basisId&&
  (preview.basisVersion==null||b.version===preview.basisVersion)):undefined;
 const sourcePaths=new Map([...docs,...(reviewRequest?.documents??[])].map(doc=>[doc.versionId,doc.path]));
 if(preview?.sourceRefresh){
  const {previousVersionId,currentVersionId,documentPath}=preview.sourceRefresh;
  sourcePaths.set(previousVersionId,documentPath);
  sourcePaths.set(currentVersionId,documentPath);
 }
 function openEvidence(span:SourceSpan,opener:HTMLElement){
  const start='lines' in span.locator?span.locator.lines.start:1;
  void read({versionId:span.versionId,sha256:span.sha256,path:sourcePaths.get(span.versionId)??span.versionId},start,opener);
 }
 function toggleReview(open:boolean){setReviewOpen(open);setSelection([]);setAnalysisVersion(undefined);}
 function toggleDocument(id:string,checked:boolean){
  setSelection(old=>checked?[...old.filter(version=>selectedDocuments.has(version)),id]:old.filter(version=>version!==id));
 }
 function confirmUnchangedDocuments(opener:HTMLElement){
  if(!view||!selectedReferences.length)return;
  setError('');
  setAcknowledgeReview({documents:selectedReferences,revision:view.revision,returnFocus:opener});
 }
 async function acknowledgeDocuments(){
  if(!acknowledgeReview)return;
  const versionIds=acknowledgeReview.documents.map(doc=>doc.versionId);
  const ok=await action(()=>api.execute('acknowledge_refresh_documents',{
   projectId:project.id,versionIds,expectedProjectRevision:acknowledgeReview.revision,
  }),'선택한 문서를 확인했습니다.');
  if(!ok)return;
  setAcknowledgedVersions(previous=>[...previous,...versionIds]);
  setSelection(previous=>previous.filter(id=>!versionIds.includes(id)));
  setAcknowledgeReview(undefined);
  onRefreshApplied?.();
 }
 function focusTab(next:string){
  chooseTab(next);
  const button=tabRefs.current[tabs.findIndex(([id])=>id===next)];
  button?.focus({preventScroll:true});
  button?.scrollIntoView?.({block:'nearest'});
 }
 function openBasisSources(){
  if(reviewOpen)toggleReview(false);
  focusTab('documents');
 }
 function previewRefreshCutover(){
  void action(async()=>{
   setRefreshCutover(null);
   const result=await api.execute<RefreshCutoverPreview>('preview_refresh_cutover',{projectId:project.id,basisId:cutoverChoice});
   setRefreshCutover(result);
  });
 }
 async function applyRefreshCutover(){
  if(!refreshCutover)return;
  const ok=await action(async()=>{
   const {basisId,token}=refreshCutover;
   const result=await api.execute<ProjectProgressView>('apply_refresh_cutover',{projectId:project.id,basisId,token});
   generation.current++;
   setViewResult({view:result});
   setSelectedBasis(undefined);
   setAnalysisVersion(undefined);
   setRefreshCutover(null);
  },'진행 기준을 개요에 연결했습니다.');
  if(ok)onRefreshApplied?.();
 }
 function chooseTab(next:string){setTab(next);if(next!=='overview')setActivated(true);}
 async function undoBatch(batch:ImportBatchSummary){
  const ok=await action(()=>api.execute('undo_import',{batchId:batch.batchId,expectedProjectRevision:view?.revision??0}),'선택한 반영을 취소했습니다.');
  if(ok&&batch.sourceBinding)onRefreshApplied?.();
 }
 async function action(fn:()=>Promise<unknown>,success?:string){if(busy)return false;setBusy(true);setError('');try{await fn();if(success)setNotice(success);setReload(n=>n+1);return true;}catch(e){setError(errorText(e));return false;}finally{setBusy(false);}}
 async function read(doc:ReadableDocument,start:number,opener:HTMLElement|null){setReader({doc,start,text:'원문을 읽는 중입니다.',totalLines:0,returnFocus:opener});try{const v=await api.read(doc.versionId,start,200);setReader(old=>old?.doc.versionId===doc.versionId&&old.start===start?{doc,start,text:v.text,totalLines:v.totalLines,returnFocus:opener}:old);}catch(e){setError(errorText(e));setReader(null);}}
 async function moreDocuments(){if(busy)return;setBusy(true);setError('');try{const next=await api.documents(project.id,page+1);setDocs(old=>[...old,...next.documents]);setPage(v=>v+1);setHasMore(next.documents.length===100);}catch(e){setError(errorText(e));}finally{setBusy(false);}}
 function basisEditor(existing?:ProgressBasis,connectSources=false){if(!view)return;setEditing({basisId:existing?.basisId??crypto.randomUUID(),version:existing?existing.version+1:1,name:existing?.name??'',kind:existing?.kind??'development',lines:existing?.tasks.map(t=>[t.taskId,t.title,t.state,t.parentId??''].join(' | ')).join('\n')??'',revision:view.revision,previous:existing,connectSources});}
 async function saveBasis(){if(!editing)return;const draft=editing;const tasks=draft.lines.split('\n').filter(s=>s.trim()).map(line=>{const [taskId,title,state='pending',parentId]=line.split('|').map(s=>s.trim());const old=draft.previous?.tasks.find(t=>t.taskId===taskId);return {taskId,title,state,revision:old?.revision??1,parentId:parentId||null,sourceSpan:old?.sourceSpan??null,verificationEvidence:old?.verificationEvidence??[]};});const selectedDocs=docs.filter(d=>selection.includes(d.versionId));if(draft.connectSources&&!selectedDocs.length)return;const ok=await action(()=>api.execute('save_progress_basis',{basis:{basisId:draft.basisId,version:draft.version,projectId:project.id,name:draft.name,kind:draft.kind,tasks,authoritativeSourceIds:draft.connectSources?[...new Set(selectedDocs.map(d=>d.sourceId))]:draft.previous?.authoritativeSourceIds??[],sourceVersionIds:draft.connectSources?selectedDocs.map(d=>d.versionId):draft.previous?.sourceVersionIds??[]},expectedProjectRevision:draft.revision}),'진행 기준을 저장했습니다.');if(ok){setEditing(null);setSelectedBasis(draft.basisId);if(draft.connectSources)onRefreshApplied?.();}}
 async function analyze(structured:boolean){
  if(analysisDisabled)return;
  await action(async()=>{
   const basisVersion=reviewDocuments?currentBasis?.version:analysisVersion;
   const job=await api.createAnalysis(project.id,selectedVersions,currentBasis?.basisId??selectedBasis,basisVersion);
   if(structured){
    setPreview(await api.parse(job.jobId));
    setNotice('');
    setTab('import');
    tabRefs.current[tabs.findIndex(([id])=>id==='import')]?.focus({preventScroll:true});
   }else{
    setNotice('Codex 분석 요청 ID: '+job.jobId);
   }
  });
 }
 return <div className="project-knowledge">
  <div className="knowledge-tabs" role="tablist" aria-label="프로젝트 자료 탐색">{tabs.map(([id,label],i)=><button type="button" key={id} ref={node=>{tabRefs.current[i]=node;}} role="tab" id={panelId+'-'+id} aria-controls={panelId} aria-selected={tab===id} tabIndex={tab===id?0:-1} onClick={()=>chooseTab(id)} onKeyDown={e=>{let n=i;if(e.key==='ArrowRight')n=(i+1)%tabs.length;else if(e.key==='ArrowLeft')n=(i+tabs.length-1)%tabs.length;else if(e.key==='Home')n=0;else if(e.key==='End')n=tabs.length-1;else return;e.preventDefault();chooseTab(tabs[n][0]);tabRefs.current[n]?.focus();}}>{label}</button>)}</div>
  <div role="tabpanel" id={panelId} aria-labelledby={panelId+'-'+tab}>
   {loadError&&<p className="alert error knowledge-inline-alert" role="alert">{loadError}</p>}{error&&!acknowledgeReview&&<p className="alert error knowledge-inline-alert" role="alert">{error}</p>}{notice&&<p className="knowledge-status knowledge-inline-alert" role="status">{notice}</p>}
   {tab==='overview'&&<>{project.progressMode==='managed'?null:children}{!loaded&&<div className="knowledge-content"><button type="button" className="subtle-button" onClick={()=>chooseTab('checklist')}>진행 기준 연결 관리</button></div>}</>}
   {loaded&&(tab==='checklist'||tab==='overview')&&<div className="knowledge-content">
    <div className="basis-cards">{view?.bases.map(b=>{const n=basisCounts(b);return <button type="button" key={b.basisId} className={'basis-card'+(currentBasis?.basisId===b.basisId?' selected':'')} onClick={()=>{setSelectedBasis(b.basisId);setAnalysisVersion(undefined);}}><span>{b.name}</span><strong>{n.verified+n.reportedComplete} / {n.total}</strong><small>{kinds[b.kind]} · 검증 {n.verified} · 미검증 보고 {n.reportedComplete} · 진행 중 {n.inProgress}</small></button>;})}</div>
    <div className="knowledge-toolbar"><h3>진행 기준</h3><button type="button" className="subtle-button" disabled={!view||busy} onClick={()=>basisEditor()}>새 진행 기준</button></div>
    {currentBasis?<><p className="small">{currentBasis.name} · 기준 버전 {currentBasis.version} · {view?.sourceFreshness==='fresh'?'원문 확인됨':view?.sourceFreshness==='unappliedChange'?'변경된 원문 검토 필요':'원문 연결·확인 필요'}</p>{tab==='checklist'&&view?.sourceFreshness==='unappliedChange'&&<div className="document-source-editor">
     <p className="small">정형 문서 분석에서 최신 기준 원문과 작업 상태를 함께 검토할 수 있습니다.</p>
     <div className="source-actions">
      <button type="button" className="subtle-button" disabled={busy} onClick={()=>{toggleReview(Boolean(reviewRequest));focusTab('documents');}}>원문 변경 검토</button>
      <button type="button" className="subtle-button" disabled={busy} onClick={()=>{setSelection([]);basisEditor(currentBasis,true);openBasisSources();}}>문서 버전 다시 연결</button>
     </div>
    </div>}<div className="source-actions"><button type="button" className="subtle-button" disabled={busy} onClick={()=>basisEditor(currentBasis)}>기준 항목 편집</button><button type="button" className="subtle-button" disabled={busy} onClick={()=>setCutover({basisId:currentBasis.basisId,revision:view!.revision})}>{view?.mode==='managed'?'기본 기준 선택':'관리 전환 미리보기'}</button></div><ul className="knowledge-tasks">{currentBasis.tasks.map(t=><li key={t.taskId}><span><b>{t.taskId}</b> {t.title}<small>작업 버전 {t.revision}{t.verified?' · 검증 근거 연결':''}</small></span><select aria-label={t.taskId+' 상태'} value={t.state} disabled={busy} onChange={e=>void action(()=>api.execute('update_progress_task',{projectId:project.id,basisId:currentBasis.basisId,version:currentBasis.version,taskId:t.taskId,change:{state:e.target.value,expectedTaskRevision:t.revision},expectedProjectRevision:view!.revision}),'작업 상태를 저장했습니다.')} >{Object.entries(labels).map(([id,label])=><option key={id} value={id}>{label}</option>)}</select></li>)}</ul></>:<p className="small">진행 기준이 아직 연결되지 않았습니다. 체크리스트를 가져오거나 새 기준을 만들어 주세요.</p>}
    {editing&&<form className="document-source-editor" onSubmit={e=>{e.preventDefault();void saveBasis();}}><h3>진행 기준 편집</h3><div className="knowledge-fields"><label className="field">기준 이름<input required value={editing.name} onChange={e=>setEditing({...editing,name:e.target.value})}/></label><label className="field">기준 종류<select value={editing.kind} disabled={!!editing.previous} onChange={e=>setEditing({...editing,kind:e.target.value as ProgressBasis['kind']})}>{Object.entries(kinds).filter(([id])=>id!=='legacy'||editing.kind==='legacy').map(([id,name])=><option key={id} value={id}>{name}</option>)}</select></label></div><label className="field">작업 목록<textarea aria-label="작업 목록" rows={8} value={editing.lines} onChange={e=>setEditing({...editing,lines:e.target.value})}/><small>한 줄에 ID | 제목 | 상태 | 상위 ID를 입력합니다. 상태는 pending, inProgress, blocked, reportedComplete, cancelled입니다. 상위 ID는 생략할 수 있습니다.</small></label><label className="candidate-select"><input type="checkbox" checked={editing.connectSources} onChange={e=>setEditing({...editing,connectSources:e.target.checked})}/>문서 탭에서 선택한 {selection.length}개 자료를 기준 원문으로 연결</label>{editing.connectSources&&<div className="source-actions"><button type="button" className="subtle-button" disabled={busy} onClick={openBasisSources}>기준 원문 선택</button></div>}<div className="knowledge-actions"><button type="button" className="subtle-button" onClick={()=>setEditing(null)}>편집 취소</button><button className="primary-button" disabled={busy||(editing.connectSources&&!docs.some(doc=>selection.includes(doc.versionId)))}>진행 기준 저장</button></div></form>}
    {cutover&&<div className="document-source-editor"><h3>현재 집계와 관리 기준 비교</h3><p>기존 집계 {project.verified+project.reportedComplete} / {project.total} → 선택 기준 {(view?.counts.verified??0)+(view?.counts.reportedComplete??0)} / {view?.counts.total??0}</p><p className="small">선택한 기준을 현재 진행 현황의 원장으로 사용합니다. 이전 집계 이력은 별도로 보존합니다.</p><div className="knowledge-actions"><button type="button" className="subtle-button" onClick={()=>setCutover(null)}>전환 취소</button><button type="button" className="primary-button" disabled={busy} onClick={()=>void action(()=>api.execute('activate_managed_progress',{projectId:project.id,basisId:cutover.basisId,expectedProjectRevision:cutover.revision}),'관리 기준을 선택했습니다.').then(ok=>{if(ok)setCutover(null);})}>관리 기준으로 전환</button></div></div>}
   </div>}
   {tab==='documents'&&<div className="knowledge-content">
    {selectingBasisSources?<div className="knowledge-toolbar">
     <p className="small">이 기준에 연결할 원문을 모두 선택해 주세요. 선택한 문서 버전으로 기존 연결이 교체됩니다.</p>
     <button type="button" className="subtle-button" disabled={busy} onClick={()=>focusTab('checklist')}>기준 편집으로 돌아가기</button>
    </div>:reviewDocuments?<div className="knowledge-toolbar">
     <h3>갱신 자료 {reviewDocuments.length}개</h3>
     <button type="button" className="text-button" onClick={()=>toggleReview(false)}>전체 문서 보기</button>
    </div>:<div className="knowledge-toolbar">
     <p className="small">같은 내용의 복사본은 한 자료로 묶습니다. 분석에는 선택한 캐시 버전을 사용합니다.</p>
     <div className="source-actions">
      {reviewRequest&&<button type="button" className="subtle-button" onClick={()=>toggleReview(true)}>갱신 자료 보기</button>}
      <button type="button" className="subtle-button" disabled={busy} onClick={()=>void action(()=>api.scan(undefined,true),'문서 자료를 다시 읽었습니다.')}>자료 새로 읽기</button>
     </div>
    </div>}
    {needsCutover&&<div className="document-source-editor">
     <h3>개요에 표시할 진행 기준</h3>
     <p className="small">검토한 변경을 개요에 표시하려면 이 프로젝트의 관리 기준을 먼저 연결해 주세요.</p>
     <label className="field">전환할 진행 기준
      <select value={cutoverChoice??''} disabled={!view||busy} onChange={e=>{setCutoverBasisId(e.target.value||null);setRefreshCutover(null);}}>
       <option value="">현재 집계를 초기 기준으로 사용</option>
       {bases.map(b=><option key={b.basisId} value={b.basisId}>{b.name} · {countText(basisCounts(b))}</option>)}
      </select>
     </label>
     {!refreshCutover&&<button type="button" className="subtle-button" disabled={!view||busy} onClick={previewRefreshCutover}>집계 전환 미리보기</button>}
     {refreshCutover&&<div className="knowledge-content">
      <strong>{refreshCutover.basisName}</strong>
      <p>{countText(refreshCutover.currentCounts)} → {countText(refreshCutover.proposedCounts)}</p>
      <p className="small">검증 완료 {refreshCutover.currentCounts.verified} → {refreshCutover.proposedCounts.verified} · 완료 보고 {refreshCutover.currentCounts.reportedComplete} → {refreshCutover.proposedCounts.reportedComplete} · 진행 중 {refreshCutover.currentCounts.inProgress} → {refreshCutover.proposedCounts.inProgress} · 막힘 {refreshCutover.currentCounts.blocked} → {refreshCutover.proposedCounts.blocked}</p>
      <div className="knowledge-actions">
       <button type="button" className="subtle-button" disabled={busy} onClick={()=>setRefreshCutover(null)}>전환 취소</button>
       <button type="button" className="primary-button" disabled={busy} onClick={()=>void applyRefreshCutover()}>관리 기준으로 전환</button>
      </div>
     </div>}
    </div>}
    {reviewDocuments&&!needsCutover&&bases.length>0&&<label className="field">분석할 진행 기준
     <select value={selectedBasis??''} disabled={busy} onChange={e=>{setSelectedBasis(e.target.value||undefined);setAnalysisVersion(undefined);}}>
      <option value="">개요에 표시하는 기본 기준</option>
      {bases.map(b=><option key={b.basisId} value={b.basisId}>{b.name} · {countText(basisCounts(b))}</option>)}
     </select>
    </label>}
    {groups.map(group=>{
     const d=group[0],checked=selectedVersions.includes(d.versionId);
     return <article key={d.versionId} className="document-source-row">
      <div className="document-source-heading">
       <label className="candidate-select">
        <input type="checkbox" aria-label={d.path+(selectingBasisSources?' 기준 원문으로 선택':' 분석에 포함')} checked={checked} disabled={busy||(!selectingBasisSources&&!checked&&selectedVersions.length>=16)} onChange={e=>toggleDocument(d.versionId,e.target.checked)}/>{d.path}
       </label>
       {reviewDocuments&&d.isBasisSource&&<span className="status-pill neutral">기준 원문</span>}
       {group.length>1&&<span className="small">동일 내용 {group.length}개 위치</span>}
      </div>
      <p className="small">{d.kind==='handover'?'개인 핸드오버':'프로젝트 문서'} · 수집 {new Date(d.capturedAt).toLocaleString('ko-KR')} · {d.bytes.toLocaleString()} bytes</p>
      <div className="source-actions">
       <button type="button" className="text-button" aria-label={d.path+' 원문 보기'} onClick={e=>void read(d,1,e.currentTarget)}>원문 보기</button>
       {!reviewDocuments&&!selectingBasisSources&&<button type="button" className="text-button" disabled={busy} onClick={()=>void action(()=>api.execute('set_document_project_link',{projectId:project.id,documentId:d.documentId,linked:false,expectedProjectRevision:view?.revision??0}),'문서 연결을 해제했습니다.')}>프로젝트 연결 해제</button>}
      </div>
      {group.length>1&&<details className="source-path"><summary>다른 위치</summary>{group.slice(1).map(v=><p key={v.versionId}>{v.path}</p>)}</details>}
     </article>;
    })}
    {!groups.length&&<p className="small">{reviewDocuments?'새로 검토할 문서가 없습니다.':'연결된 문서가 없습니다. 설정에서 문서 폴더를 등록하고 자료를 읽어 주세요.'}</p>}
    {!reviewDocuments&&hasMore&&<button type="button" className="subtle-button" disabled={busy} onClick={()=>void moreDocuments()}>문서 더 보기</button>}
    {!reviewDocuments&&!selectingBasisSources&&currentBasis?.versions&&currentBasis.versions.length>1&&<label className="field">분석에 적용할 기준 버전<select value={analysisVersion??currentBasis.version} onChange={e=>setAnalysisVersion(Number(e.target.value))}>{currentBasis.versions.map(version=><option key={version} value={version}>{currentBasis.name} · 버전 {version}</option>)}</select></label>}
    <div className="knowledge-actions">
     <span className="small">선택 {selectedVersions.length}개{selectingBasisSources?'':' / 최대 16개'}</span>
     {!selectingBasisSources&&<>
      <button type="button" className="subtle-button" disabled={analysisDisabled} onClick={()=>void analyze(true)}>정형 문서 분석</button>
      <button type="button" className="primary-button" disabled={analysisDisabled} onClick={()=>void analyze(false)}>Codex 분석 요청</button>
      {reviewDocuments&&<button type="button" className="text-button" disabled={busy||!view||!selectedReferences.length} onClick={e=>confirmUnchangedDocuments(e.currentTarget)}>변경 없음으로 확인</button>}
     </>}
    </div>
    {!reviewDocuments&&!selectingBasisSources&&<button type="button" className="text-button" onClick={()=>void action(async()=>{const value=await api.execute<{documents:DocumentVersion[]}>('list_unlinked_documents',{page:0});setUnlinked(value.documents??[]);})}>미분류 문서 확인</button>}
    {!reviewDocuments&&!selectingBasisSources&&unlinked?.map(d=><article key={d.versionId} className="document-source-row"><strong>{d.path}</strong><p className="small">프로젝트 연결을 확인해 주세요.</p><button type="button" className="subtle-button" disabled={busy} onClick={()=>void action(()=>api.execute('set_document_project_link',{projectId:project.id,documentId:d.documentId,linked:true,expectedProjectRevision:view?.revision??0}),'문서를 연결했습니다.')}>이 프로젝트에 연결</button></article>)}
   </div>}
   {tab==='import'&&<div className="knowledge-content">
    <h3>문서 분석 요청과 검토</h3>
    <p className="small">문서 탭에서 자료를 선택해 요청합니다. 요청 ID를 현재 Codex에 전달하면 허용한 원문을 분석해 결과를 제출할 수 있습니다.</p>
    {jobs.map(j=><div className="analysis-job" key={j.jobId}><span>{j.jobId}<small>{j.kind==='progressAnalysis'?'진행 현황 분석':j.kind==='dailyReport'?'일일보고':'게시 문서 초안'} · {j.state==='pending'?'분석자 연결 대기':j.state==='claimed'?'분석 중':j.state==='completed'?'검토 대기':j.state}</small></span>{j.kind==='progressAnalysis'&&j.state==='completed'&&<button type="button" className="subtle-button" onClick={()=>void action(async()=>setPreview(await api.preview(j.jobId)))}>결과 검토</button>}</div>)}
    {!jobs.length&&!preview&&<p className="small">분석 요청이 없습니다.</p>}
    {preview&&<ImportReview key={preview.jobId} api={api} preview={preview} basis={importBasis} sourcePaths={sourcePaths}
     initialMode={preview.sourceRefresh||preview.sourceRefreshIssue||(reviewRequested&&preview.candidates.some(c=>c.kind==='currentTaskUpdate'))?'current':'history'}
     onReadSource={openEvidence} onPreviewUpdated={next=>setPreview(old=>old?.jobId===next.jobId?next:old)} recheckSources={Boolean(reviewDocuments)} onApplied={()=>{setReload(n=>n+1);onRefreshApplied?.();}}/>}
   </div>}
   {tab==='work'&&<div className="knowledge-content"><div className="knowledge-toolbar"><h3>일자별 업무와 근거</h3><div className="knowledge-actions"><label>시작일 <input aria-label="작업 이력 시작일" type="date" value={from} onChange={e=>setFrom(e.target.value)}/></label><label>종료일 <input aria-label="작업 이력 종료일" type="date" value={through} onChange={e=>setThrough(e.target.value)}/></label><button type="button" className="subtle-button" onClick={()=>setReload(n=>n+1)}>이력 조회</button></div></div>{history?.workEntries.map((entry,i)=>{const e=entry as Record<string,Json>;const change=e.proposedChanges as Record<string,Json>;return <article className="document-source-row" key={i}><strong>{String(e.workDate??'날짜 확인 필요')}</strong><p>{String(change?.text??'업무 기록')}</p><small>문서 작성일 {String(e.authoredDate??'미기록')}</small></article>;})}{history&&!history.workEntries.length&&<p className="small">선택한 기간에 승인한 업무 기록이 없습니다.</p>}
    {view&&<details className="source-path" open={showBasisChart} onToggle={e=>setShowBasisChart(e.currentTarget.open)}>
     <summary>기준별 진행 차트</summary>
     {showBasisChart&&<KnowledgeHistory key={view.basis?.basisId??'legacy'} api={api} project={project} progress={view}
      refreshVersion={refreshVersion+reload+historyRefresh} onRefresh={()=>setHistoryRefresh(n=>n+1)}/>}
    </details>}
    <h3 className="detail-subheading">반영 내역</h3>
    {batches.map(b=>{
     const binding=b.sourceBinding;
     return <div className="analysis-job" key={b.batchId}>
     <span>{b.createdAt?new Date(b.createdAt).toLocaleString('ko-KR'):b.batchId}<small>{b.active?'반영됨':'취소됨'}</small>
      {binding&&<>
       <small>원문 버전 {binding.previousVersionId} → {binding.currentVersionId}</small>
       <span className="source-actions">{([
        ['이전 원문 보기',binding.previousVersionId,binding.previousSha256],
        ['반영한 원문 보기',binding.currentVersionId,binding.currentSha256],
       ] as const).map(([label,versionId,sha256])=><button type="button" className="text-button" key={versionId}
        onClick={e=>void read({versionId,sha256,path:sourcePaths.get(versionId)??versionId},1,e.currentTarget)}>{label}</button>)}</span>
      </>}
     </span>
     {b.active&&<button type="button" className="subtle-button" disabled={busy} onClick={()=>void undoBatch(b)}>반영 취소</button>}
    </div>;})}
    <details className="source-path"><summary>이전 집계 이력 보관</summary><p>기준이 기록되지 않은 과거 관측을 별도 기준으로 보관합니다.</p><button type="button" className="subtle-button" onClick={()=>void action(async()=>setLegacyPreview(await api.execute('preview_legacy_archive',{projectId:project.id,from,through})))}>보관 미리보기</button>{legacyPreview&&<><p>보관할 실제 관측 {legacyPreview.points.length}개</p><button type="button" className="primary-button" disabled={busy||!legacyPreview.points.length} onClick={()=>void action(()=>api.execute('archive_legacy_history',{projectId:project.id,from,through,expectedProjectRevision:legacyPreview.expectedProjectRevision,previewHash:legacyPreview.previewHash}),'이전 집계를 보관했습니다.')}>이전 집계 보관</button></>}</details></div>}
  </div>
  {acknowledgeReview&&<Dialog title="변경 없음으로 확인" returnFocus={acknowledgeReview.returnFocus} onClose={()=>{if(!busy)setAcknowledgeReview(undefined);}}>
   <p className="small">선택한 참고 문서 버전을 확인 완료로 기록합니다. 진행률은 현재 수치를 유지합니다.</p>
   <ul>{acknowledgeReview.documents.map(doc=><li key={doc.versionId}>{doc.path}</li>)}</ul>
   {error&&<p className="alert error" role="alert">{error}</p>}
   <div className="knowledge-actions">
    <button type="button" className="subtle-button" disabled={busy} onClick={()=>setAcknowledgeReview(undefined)}>취소</button>
    <button type="button" className="primary-button" disabled={busy} onClick={()=>void acknowledgeDocuments()}>{busy?'확인 처리 중':'선택 자료 확인 처리'}</button>
   </div>
  </Dialog>}
  {reader&&<Dialog title={'문서 원문 · '+reader.doc.path} wide returnFocus={reader.returnFocus} onClose={()=>setReader(null)}><p className="small">수집한 캐시 버전 {reader.doc.versionId} · SHA-256 {reader.doc.sha256}</p><p className="small">{reader.start}행부터 최대 200행 · 전체 {reader.totalLines}행</p><pre className="document-reader" tabIndex={0}>{reader.text}</pre><div className="knowledge-actions"><button type="button" className="subtle-button" disabled={reader.start===1} onClick={()=>void read(reader.doc,Math.max(1,reader.start-200),reader.returnFocus)}>이전 구간</button><button type="button" className="subtle-button" disabled={reader.start+200>reader.totalLines} onClick={()=>void read(reader.doc,reader.start+200,reader.returnFocus)}>다음 구간</button></div></Dialog>}
 </div>;
}
