-- Two of Datum's episode 06-11 reviews were opened from WunderGraph's section of
-- the portal, so WunderGraph's members could see them. Move any review of those
-- six Datum videos that is filed under WunderGraph back to Datum. Reviews have
-- no partner in their id, cut keys or other tables, so only these columns change.
UPDATE reviews
SET collaborator_id = 'datum', organization_id = 'datum'
WHERE collaborator_id = 'wundergraph'
	AND video_id IN (
		'iu28tk3y7hmtdt4qzomt4fy9',
		'exta4w6hzwcm0v4esbzwqtgz',
		'wer4domwuf9u4e0lcpdkllrc',
		'ast4k0lzwqoniwlyj84x1pdd',
		'qi6vnnsh8sonjuoh5657gf58',
		'kgxkj3cim5ctl2gd9b750ots'
	);
