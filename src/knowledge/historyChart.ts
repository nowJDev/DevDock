// 과거 수치의 기준 버전과 범위를 검증하고 일별 차트 입력으로 변환한다.
import type {DailyProgressPoint} from '../contracts';
import type {DailyHistoryPoint,HistoryPoint,ProjectHistory} from './contracts';
export function rangeDays(from:string,through:string):number|null{
 if(!/^\d{4}-\d{2}-\d{2}$/.test(from)||!/^\d{4}-\d{2}-\d{2}$/.test(through))return null;
 const a=new Date(from+'T00:00:00Z'),b=new Date(through+'T00:00:00Z');
 if(!Number.isFinite(+a)||!Number.isFinite(+b)||a.toISOString().slice(0,10)!==from||b.toISOString().slice(0,10)!==through)return null;
 const count=(+b-+a)/86400000+1;return Number.isInteger(count)&&count>=1&&count<=366?count:null;
}
type ChartRecord = (HistoryPoint|DailyHistoryPoint)&{counts:NonNullable<HistoryPoint['counts']>};

export function historyChartRecords(history:ProjectHistory,version:number,unified=false):ChartRecord[]{
 const records=unified&&history.dailyPoints?history.dailyPoints:history.points.filter(p=>p.basisVersion===version);
 return records.filter((point):point is ChartRecord=>point.counts!==null&&(point.coverage==='complete'||point.coverage==='legacyUnknown'));
}

export function historyChartPoints(history:ProjectHistory,version:number,name:string,unified=false):DailyProgressPoint[]{
 return historyChartRecords(history,version,unified).map(point=>({
  projectId:history.projectId,date:point.date,at:point.capturedAt,total:point.counts.total,
  verified:point.counts.verified,reportedComplete:point.counts.reportedComplete,inProgress:point.counts.inProgress??null,
  trackingBasis:point.trackingBasis??name,sourceCapturedAt:point.sourceCapturedAt,basisVersion:point.basisVersion,
  origin:point.origin,coverage:point.coverage,sourceSpans:point.sourceSpans,approvedCurrent:point.approvedCurrent,
  ...('segmentId' in point?{segmentId:point.segmentId,boundary:point.boundary}:{}),
 }));
}
