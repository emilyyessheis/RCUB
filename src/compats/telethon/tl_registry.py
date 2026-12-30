# TL constructor registry generated from grammers-tl-types 0.12
# tl/api.tl (TL layer 233): name, constructor id, fields in
# Telethon __init__ order (required, optional, flag booleans).
# T = tl.types, N = namespaced type, F = tl.functions request.
# Loaded lazily by the sidecar stub installer; classes are
# created on first use, one canonical class per constructor.
TL_REGISTRY = """
T BoolFalse bc799737 
T BoolTrue 997275b5 
T True 3fedd339 
T Error c4b9f9bb code,text
T Null 56730bcc 
T InputPeerEmpty 7f3b18ea 
T InputPeerSelf 7da07ec9 
T InputPeerChat 35a95cb9 chat_id
T InputPeerUser dde8a54c user_id,access_hash
T InputPeerChannel 27bcbbfc channel_id,access_hash
T InputPeerUserFromMessage a87b0a1c peer,msg_id,user_id
T InputPeerChannelFromMessage bd2a0840 peer,msg_id,channel_id
T InputUserEmpty b98886cf 
T InputUserSelf f7c1b13f 
T InputUser f21158c6 user_id,access_hash
T InputUserFromMessage 1da448e2 peer,msg_id,user_id
T InputPhoneContact 6a1dc4be client_id,phone,first_name,last_name,note
T InputFile f52ff27f id,parts,name,md5_checksum
T InputFileBig fa4f0bb5 id,parts,name
T InputFileStoryDocument 62dc8b48 id
T InputMediaEmpty 9664f57f 
T InputMediaUploadedPhoto 7d8375da file,stickers,ttl_seconds,video,spoiler,live_photo
T InputMediaPhoto e3af4434 id,ttl_seconds,video,spoiler,live_photo
T InputMediaGeoPoint f9c44144 geo_point
T InputMediaContact f8ab7dfb phone_number,first_name,last_name,vcard
T InputMediaUploadedDocument 37c9330 file,mime_type,attributes,thumb,stickers,video_cover,video_timestamp,ttl_seconds,nosound_video,force_file,spoiler
T InputMediaDocument a8763ab5 id,video_cover,video_timestamp,ttl_seconds,query,spoiler
T InputMediaVenue c13d1c11 geo_point,title,address,provider,venue_id,venue_type
T InputMediaPhotoExternal e5bbfe1a url,ttl_seconds,spoiler
T InputMediaDocumentExternal 779600f9 url,ttl_seconds,video_cover,video_timestamp,spoiler
T InputMediaGame d33f43f3 id
T InputMediaInvoice 405fef0d title,description,invoice,payload,provider_data,photo,provider,start_param,extended_media
T InputMediaGeoLive 971fa843 geo_point,heading,period,proximity_notification_radius,stopped
T InputMediaPoll 883a4108 poll,correct_answers,attached_media,solution,solution_entities,solution_media
T InputMediaDice e66fbf7b emoticon
T InputMediaStory 89fdd778 peer,id
T InputMediaWebPage c21b8849 url,force_large_media,force_small_media,optional
T InputMediaPaidMedia c4103386 stars_amount,extended_media,payload
T InputMediaTodo 9fc55fde todo
T InputMediaStakeDice f3a9244a game_hash,ton_amount,client_seed
T InputMediaWidget 44f6c04e width,height,html,public_data,chat_data,allow_queries,shared_widget
T InputMediaWidgetId 7c855cb5 widget_id,chat_data
T InputChatPhotoEmpty 1ca48f57 
T InputChatUploadedPhoto bdcdaec0 file,video,video_start_ts,video_emoji_markup
T InputChatPhoto 8953ad37 id
T InputGeoPointEmpty e4c123d6 
T InputGeoPoint 48222faf lat,long,accuracy_radius
T InputPhotoEmpty 1cd7bf0d 
T InputPhoto 3bb3b94a id,access_hash,file_reference
T InputFileLocation dfdaabe1 volume_id,local_id,secret,file_reference
T InputEncryptedFileLocation f5235d55 id,access_hash
T InputDocumentFileLocation bad07584 id,access_hash,file_reference,thumb_size
T InputSecureFileLocation cbc7ee28 id,access_hash
T InputTakeoutFileLocation 29be5899 
T InputPhotoFileLocation 40181ffe id,access_hash,file_reference,thumb_size
T InputPhotoLegacyFileLocation d83466f3 id,access_hash,file_reference,volume_id,local_id,secret
T InputPeerPhotoFileLocation 37257e99 peer,photo_id,big
T InputStickerSetThumb 9d84f3db stickerset,thumb_version
T InputGroupCallStream 598a92a call,time_ms,scale,video_channel,video_quality
T PeerUser 59511722 user_id
T PeerChat 36c6019a chat_id
T PeerChannel a2a5371e channel_id
N storage FileUnknown aa963b05 
N storage FilePartial 40bc6f52 
N storage FileJpeg 7efe0e 
N storage FileGif cae1aadf 
N storage FilePng a4f63c0 
N storage FilePdf ae1e508d 
N storage FileMp3 528a0677 
N storage FileMov 4b09ebbc 
N storage FileMp4 b3cea0e4 
N storage FileWebp 1081464c 
T UserEmpty d3bc4b7a id
T User b1b8cc83 id,access_hash,first_name,last_name,username,phone,photo,status,bot_info_version,restriction_reason,bot_inline_placeholder,lang_code,emoji_status,usernames,stories_max_id,color,profile_color,bot_active_users,bot_verification_icon,send_paid_messages_stars,linked_community_id,self,contact,mutual_contact,deleted,bot,bot_chat_history,bot_nochats,verified,restricted,min,bot_inline_geo,support,scam,apply_min_photo,fake,bot_attach_menu,premium,attach_menu_enabled,bot_can_edit,close_friend,stories_hidden,stories_unavailable,contact_require_premium,bot_business,bot_has_main_app,bot_forum_view,bot_forum_can_manage_topics,bot_can_manage_bots,bot_guestchat,bot_guard,bot_forum_sidebar
T UserProfilePhotoEmpty 4f11bae1 
T UserProfilePhoto 82d1f706 photo_id,dc_id,stripped_thumb,has_video,personal
T UserStatusEmpty 9d05049 
T UserStatusOnline edb93949 expires
T UserStatusOffline 8c703f was_online
T UserStatusRecently 7b197dc8 by_me
T UserStatusLastWeek 541a1d1a by_me
T UserStatusLastMonth 65899777 by_me
T ChatEmpty 29562865 id
T Chat 41cbf256 id,title,photo,participants_count,date,version,migrated_to,admin_rights,default_banned_rights,creator,left,deactivated,call_active,call_not_empty,noforwards
T ChatForbidden 6592a1a7 id,title
T Channel 7ad15240 id,title,photo,date,access_hash,username,restriction_reason,admin_rights,banned_rights,default_banned_rights,participants_count,usernames,stories_max_id,color,profile_color,emoji_status,level,subscription_until_date,bot_verification_icon,send_paid_messages_stars,linked_monoforum_id,linked_community_id,pinned_msg_id,creator,left,broadcast,verified,megagroup,restricted,signatures,min,scam,has_link,has_geo,slowmode_enabled,call_active,call_not_empty,fake,gigagroup,noforwards,join_to_send,join_request,forum,stories_hidden,stories_hidden_min,stories_unavailable,signature_profiles,autotranslation,broadcast_messages_allowed,monoforum,forum_tabs,in_news,forum_sidebar
T ChannelForbidden 17d493d5 id,access_hash,title,until_date,broadcast,megagroup,monoforum
T CommunityForbidden fd3cdab8 id,title,access_hash
T Community 65efe954 id,title,photo,date,access_hash,admin_rights,default_banned_rights,creator,left,min,collapsed_in_dialogs
T ChatFull 2633421b id,about,participants,notify_settings,chat_photo,exported_invite,bot_info,pinned_msg_id,folder_id,call,ttl_period,groupcall_default_join_as,theme_emoticon,requests_pending,recent_requesters,available_reactions,reactions_limit,can_set_username,has_scheduled,translations_disabled,has_welcome_messages
T ChannelFull c4c4dd40 id,about,read_inbox_max_id,read_outbox_max_id,unread_count,chat_photo,notify_settings,bot_info,pts,participants_count,admins_count,kicked_count,banned_count,online_count,exported_invite,migrated_from_chat_id,migrated_from_max_id,pinned_msg_id,stickerset,available_min_id,folder_id,linked_chat_id,location,slowmode_seconds,slowmode_next_send_date,stats_dc,call,ttl_period,pending_suggestions,groupcall_default_join_as,theme_emoticon,requests_pending,recent_requesters,default_send_as,available_reactions,reactions_limit,stories,wallpaper,boosts_applied,boosts_unrestrict,emojiset,bot_verification,stargifts_count,send_paid_messages_stars,main_tab,guard_bot_id,share_theme,can_view_participants,can_set_username,can_set_stickers,hidden_prehistory,can_set_location,has_scheduled,can_view_stats,blocked,can_delete_channel,antispam,participants_hidden,translations_disabled,stories_pinned_available,view_forum_as_messages,restricted_sponsored,can_view_revenue,paid_media_allowed,can_view_stars_revenue,paid_reactions_available,stargifts_available,paid_messages_available,has_welcome_messages
T CommunityFull cbb7a507 id,about,chat_photo,linked_peers,admins_count,kicked_count,peer_link_requests_pending
T ChatParticipant 38e79fde user_id,inviter_id,date,rank
T ChatParticipantCreator e1f867b8 user_id,rank
T ChatParticipantAdmin 360d5d2 user_id,inviter_id,date,rank
T ChatParticipantsForbidden 8763d3e1 chat_id,self_participant
T ChatParticipants 3cbc93f8 chat_id,participants,version
T ChatPhotoEmpty 37c1011c 
T ChatPhoto 1c6e1c11 photo_id,dc_id,stripped_thumb,has_video
T MessageEmpty 90a6ca84 id,peer_id
T Message 7600b9d3 id,peer_id,date,message,from_id,from_boosts_applied,from_rank,saved_peer_id,fwd_from,via_bot_id,via_business_bot_id,guestchat_via_from,reply_to,media,reply_markup,entities,views,forwards,replies,edit_date,post_author,grouped_id,reactions,restriction_reason,ttl_period,quick_reply_shortcut_id,effect,factcheck,report_delivery_until_date,paid_message_stars,suggested_post,schedule_repeat_period,summary_from_language,rich_message,out,mentioned,media_unread,silent,post,from_scheduled,legacy,edit_hide,pinned,noforwards,invert_media,offline,video_processing_pending,paid_suggested_post_stars,paid_suggested_post_ton
T MessageService 7a800e0a id,peer_id,date,action,from_id,saved_peer_id,reply_to,reactions,ttl_period,out,mentioned,media_unread,reactions_are_possible,silent,post,legacy
T MessageMediaEmpty 3ded6320 
T MessageMediaPhoto e216eb63 photo,ttl_seconds,video,spoiler,live_photo
T MessageMediaGeo 56e0d474 geo
T MessageMediaContact 70322949 phone_number,first_name,last_name,vcard,user_id
T MessageMediaUnsupported 9f84f49e 
T MessageMediaDocument 52d8ccd9 document,alt_documents,video_cover,video_timestamp,ttl_seconds,nopremium,spoiler,video,round,voice
T MessageMediaWebPage ddf10c3b webpage,force_large_media,force_small_media,manual,safe
T MessageMediaVenue 2ec0533f geo,title,address,provider,venue_id,venue_type
T MessageMediaGame fdb19008 game
T MessageMediaInvoice f6a548d3 title,description,currency,total_amount,start_param,photo,receipt_msg_id,extended_media,shipping_address_requested,test
T MessageMediaGeoLive b940c666 geo,period,heading,proximity_notification_radius
T MessageMediaPoll 773f4e66 poll,results,attached_media
T MessageMediaDice 8cbec07 value,emoticon,game_outcome
T MessageMediaStory 68cb6283 peer,id,story,via_mention
T MessageMediaGiveaway aa073beb channels,quantity,until_date,countries_iso2,prize_description,months,stars,only_new_subscribers,winners_are_visible
T MessageMediaGiveawayResults ceaa3ea1 channel_id,launch_msg_id,winners_count,unclaimed_count,winners,until_date,additional_peers_count,months,stars,prize_description,only_new_subscribers,refunded
T MessageMediaPaidMedia a8852491 stars_amount,extended_media
T MessageMediaToDo 8a53b014 todo,completions
T MessageMediaVideoStream ca5cab89 call,rtmp_stream
T MessageMediaWidget 2238f214 width,height,payload,public_data,public_data_hash,chat_data,widget_id,is_copy,can_query,background_query
T MessageActionEmpty b6aef7b0 
T MessageActionChatCreate bd47cbad title,users
T MessageActionChatEditTitle b5a1ce5a title
T MessageActionChatEditPhoto 7fcb13a8 photo
T MessageActionChatDeletePhoto 95e3fbef 
T MessageActionChatAddUser 15cefd00 users
T MessageActionChatDeleteUser a43f30cc user_id
T MessageActionChatJoinedByLink 31224c3 inviter_id
T MessageActionChannelCreate 95d2ac92 title
T MessageActionChatMigrateTo e1037f92 channel_id
T MessageActionChannelMigrateFrom ea3948e9 title,chat_id
T MessageActionPinMessage 94bd38ed 
T MessageActionHistoryClear 9fbab604 
T MessageActionGameScore 92a72876 game_id,score
T MessageActionPaymentSentMe ffa00ccc currency,total_amount,payload,charge,info,shipping_option_id,subscription_until_date,recurring_init,recurring_used
T MessageActionPaymentSent c624b16e currency,total_amount,invoice_slug,subscription_until_date,recurring_init,recurring_used
T MessageActionPhoneCall 80e11a7f call_id,reason,duration,video
T MessageActionScreenshotTaken 4792929b 
T MessageActionCustomAction fae69f56 message
T MessageActionBotAllowed c516d679 domain,app,attach_menu,from_request
T MessageActionSecureValuesSentMe 1b287353 values,credentials
T MessageActionSecureValuesSent d95c6154 types
T MessageActionContactSignUp f3f25f76 
T MessageActionGeoProximityReached 98e0d697 from_id,to_id,distance
T MessageActionGroupCall 7a0d7f42 call,duration
T MessageActionInviteToGroupCall 502f92f7 call,users
T MessageActionSetMessagesTTL 3c134d7b period,auto_setting_from
T MessageActionGroupCallScheduled b3a07661 call,schedule_date
T MessageActionSetChatTheme b91bbd3a theme
T MessageActionChatJoinedByRequest ebbca3cb 
T MessageActionWebViewDataSentMe 47dd8079 text,data
T MessageActionWebViewDataSent b4c38cb5 text
T MessageActionGiftPremium 48e91302 currency,amount,days,crypto_currency,crypto_amount,message
T MessageActionTopicCreate d999256 title,icon_color,icon_emoji_id,title_missing
T MessageActionTopicEdit c0944820 title,icon_emoji_id,closed,hidden
T MessageActionSuggestProfilePhoto 57de635e photo
T MessageActionRequestedPeer 31518e9b button_id,peers
T MessageActionSetChatWallPaper 5060a3f4 wallpaper,same,for_both
T MessageActionGiftCode 31c48347 days,slug,boost_peer,currency,amount,crypto_currency,crypto_amount,message,via_giveaway,unclaimed
T MessageActionGiveawayLaunch a80f51e4 stars
T MessageActionGiveawayResults 87e2f155 winners_count,unclaimed_count,stars
T MessageActionBoostApply cc02aa6d boosts
T MessageActionRequestedPeerSentMe 93b31848 button_id,peers
T MessageActionPaymentRefunded 41b3e202 peer,currency,total_amount,charge,payload
T MessageActionGiftStars 45d5b021 currency,amount,stars,crypto_currency,crypto_amount,transaction_id
T MessageActionPrizeStars b00c47a2 stars,transaction_id,boost_peer,giveaway_msg_id,unclaimed
T MessageActionStarGift ea2c31d3 gift,message,convert_stars,upgrade_msg_id,upgrade_stars,from_id,peer,saved_id,prepaid_upgrade_hash,gift_msg_id,to_id,gift_num,name_hidden,saved,converted,upgraded,refunded,can_upgrade,prepaid_upgrade,upgrade_separate,auction_acquired
T MessageActionStarGiftUnique 7e1c1187 gift,can_export_at,transfer_stars,from_id,peer,saved_id,resale_amount,can_transfer_at,can_resell_at,drop_original_details_stars,can_craft_at,message,upgrade,transferred,saved,refunded,prepaid_upgrade,assigned,from_offer,craft,name_hidden
T MessageActionPaidMessagesRefunded ac1f1fcd count,stars
T MessageActionPaidMessagesPrice 84b88578 stars,broadcast_messages_allowed
T MessageActionConferenceCall 2ffe2f7a call_id,duration,other_participants,missed,active,video
T MessageActionTodoCompletions cc7c5c89 completed,incompleted
T MessageActionTodoAppendTasks c7edbc83 list
T MessageActionSuggestedPostApproval ee7a1596 reject_comment,schedule_date,price,rejected,balance_too_low
T MessageActionSuggestedPostSuccess 95ddcf69 price
T MessageActionSuggestedPostRefund 69f916f8 payer_initiated
T MessageActionGiftTon a8a3c699 currency,amount,crypto_currency,crypto_amount,transaction_id
T MessageActionSuggestBirthday 2c8f2a25 birthday
T MessageActionStarGiftPurchaseOffer 774278d4 gift,price,expires_at,accepted,declined
T MessageActionStarGiftPurchaseOfferDeclined 73ada76b gift,price,expired
T MessageActionNewCreatorPending b07ed085 new_creator_id
T MessageActionChangeCreator e188503b new_creator_id
T MessageActionNoForwardsToggle bf7d6572 prev_value,new_value
T MessageActionNoForwardsRequest 3e2793ba prev_value,new_value,expired
T MessageActionPollAppendAnswer 9da1cd6c answer
T MessageActionPollDeleteAnswer 399674dc answer
T MessageActionManagedBotCreated 16605e3e bot_id
T MessageActionChangeCommunity 5d20bae8 community_id
T MessageActionChatJoinedViaCommunity 4a8bfe80 community_id
T MessageActionGramTransfer 9329ea33 amount,peer_address,transaction_id,comment,comment_encrypted
T MessageActionWalletTonConnectRequest 69b8c4bf session_id,expires,topic,trace_id,dapp_name,accepted,declined
T MessageActionNoPaidMessagesTokenUsed c1d2f1c6 
T Dialog fc89f7f3 peer,top_message,read_inbox_max_id,read_outbox_max_id,unread_count,unread_mentions_count,unread_reactions_count,unread_poll_votes_count,notify_settings,pts,draft,folder_id,ttl_period,pinned,unread_mark,view_forum_as_messages
T DialogFolder 71bd134c folder,peer,top_message,unread_muted_peers_count,unread_unmuted_peers_count,unread_muted_messages_count,unread_unmuted_messages_count,pinned
T DialogCommunity f78a0973 community_id,notify_settings,pinned
T PhotoEmpty 2331b22d id
T Photo fb197a65 id,access_hash,file_reference,date,sizes,dc_id,video_sizes,has_stickers
T PhotoSizeEmpty e17e23c type
T PhotoSize 75c78e60 type,w,h,size
T PhotoCachedSize 21e1ad6 type,w,h,bytes
T PhotoStrippedSize e0b0bc2e type,bytes
T PhotoSizeProgressive fa3efb95 type,w,h,sizes
T PhotoPathSize d8214d41 type,bytes
T GeoPointEmpty 1117dd5f 
T GeoPoint b2a2f663 long,lat,access_hash,accuracy_radius
N auth SentCode 5e002502 type,phone_code_hash,next_type,timeout
N auth SentCodeSuccess 2390fe44 authorization
N auth SentCodePaymentRequired f8827ebf store_product,phone_code_hash,support_email_address,support_email_subject,premium_days,currency,amount
N auth Authorization 2ea2c0d4 user,otherwise_relogin_days,tmp_sessions,future_auth_token,setup_password_required
N auth AuthorizationSignUpRequired 44747e9a terms_of_service
N auth ExportedAuthorization b434e2b8 id,bytes
T InputNotifyPeer b8bc5b0c peer
T InputNotifyUsers 193b4417 
T InputNotifyChats 4a95e84e 
T InputNotifyBroadcasts b1db7c7e 
T InputNotifyForumTopic 5c467992 peer,top_msg_id
T InputNotifyCommunity 27bb1adc community
T InputPeerNotifySettings cacb6ae2 show_previews,silent,mute_until,sound,stories_muted,stories_hide_sender,stories_sound
T PeerNotifySettings 99622c0c show_previews,silent,mute_until,ios_sound,android_sound,other_sound,stories_muted,stories_hide_sender,stories_ios_sound,stories_android_sound,stories_other_sound
T PeerSettings f47741f7 geo_distance,request_chat_title,request_chat_date,business_bot_id,business_bot_manage_url,charge_paid_message_stars,registration_month,phone_country,name_change_date,photo_change_date,report_spam,add_contact,block_contact,share_contact,need_contacts_exception,report_geo,autoarchived,invite_members,request_chat_broadcast,business_bot_paused,business_bot_can_reply
T WallPaper a437c3ed id,access_hash,slug,document,settings,creator,default,pattern,dark
T WallPaperNoFile e0804116 id,settings,default,dark
T InputReportReasonSpam 58dbcab8 
T InputReportReasonViolence 1e22c78d 
T InputReportReasonPornography 2e59d922 
T InputReportReasonChildAbuse adf44ee3 
T InputReportReasonOther c1e4a2b1 
T InputReportReasonCopyright 9b89f93a 
T InputReportReasonGeoIrrelevant dbd4feed 
T InputReportReasonFake f5ddd6e7 
T InputReportReasonIllegalDrugs a8eb2be 
T InputReportReasonPersonalDetails 9ec7863d 
T UserFull b90c2afd id,settings,notify_settings,common_chats_count,about,personal_photo,profile_photo,fallback_photo,bot_info,pinned_msg_id,folder_id,ttl_period,theme,private_forward_name,bot_group_admin_rights,bot_broadcast_admin_rights,wallpaper,stories,business_work_hours,business_location,business_greeting_message,business_away_message,business_intro,birthday,personal_channel_id,personal_channel_message,stargifts_count,starref_program,bot_verification,send_paid_messages_stars,disallowed_gifts,stars_rating,stars_my_pending_rating,stars_my_pending_rating_date,main_tab,saved_music,note,bot_manager_id,wallet_card,share_theme,blocked,phone_calls_available,phone_calls_private,can_pin_message,has_scheduled,video_calls_available,voice_messages_forbidden,translations_disabled,stories_pinned_available,blocked_my_stories_from,wallpaper_overridden,contact_require_premium,read_dates_private,sponsored_enabled,can_view_revenue,bot_can_manage_emoji_status,display_gifts_button,noforwards_my_enabled,noforwards_peer_enabled,unofficial_security_risk
T Contact 145ade0b user_id,mutual
T ImportedContact c13e3c50 user_id,client_id
T ContactStatus 16d9703b user_id,status
N contacts ContactsNotModified b74ba9d2 
N contacts Contacts eae87e42 contacts,saved_count,users
N contacts ImportedContacts 77d01c3b imported,popular_invites,retry_contacts,users
N contacts Blocked ade1591 blocked,chats,users
N contacts BlockedSlice e1664194 count,blocked,chats,users
N messages Dialogs 15ba6c40 dialogs,messages,chats,users
N messages DialogsSlice 71e094f3 count,dialogs,messages,chats,users
N messages DialogsNotModified f0e3e596 count
N messages Messages 1d73e7ea messages,topics,chats,users
N messages MessagesSlice 5f206716 count,messages,topics,chats,users,next_rate,offset_id_offset,search_flood,inexact
N messages ChannelMessages c776ba4e pts,count,messages,topics,chats,users,offset_id_offset,inexact
N messages MessagesNotModified 74535f21 count
N messages Chats 64ff9fd5 chats
N messages ChatsSlice 9cd81144 count,chats
N messages ChatFull e5d7d19c full_chat,chats,users
N messages AffectedHistory b45c69d1 pts,pts_count,offset
T InputMessagesFilterEmpty 57e2f66c 
T InputMessagesFilterPhotos 9609a51c 
T InputMessagesFilterVideo 9fc00e65 
T InputMessagesFilterPhotoVideo 56e9f0e4 
T InputMessagesFilterDocument 9eddf188 
T InputMessagesFilterUrl 7ef0dd87 
T InputMessagesFilterGif ffc86587 
T InputMessagesFilterVoice 50f5c392 
T InputMessagesFilterMusic 3751b49e 
T InputMessagesFilterChatPhotos 3a20ecb8 
T InputMessagesFilterPhoneCalls 80c99768 missed
T InputMessagesFilterRoundVoice 7a7c17a4 
T InputMessagesFilterRoundVideo b549da53 
T InputMessagesFilterMyMentions c1f8e69a 
T InputMessagesFilterGeo e7026d0d 
T InputMessagesFilterContacts e062db83 
T InputMessagesFilterPinned 1bb00451 
T InputMessagesFilterPoll fa2bc90a 
T UpdateNewMessage 1f2b0afd message,pts,pts_count
T UpdateMessageID 4e90bfd6 id,random_id
T UpdateDeleteMessages a20db0e5 messages,pts,pts_count
T UpdateUserTyping 2a17bf5c user_id,action,top_msg_id
T UpdateChatUserTyping 83487af0 chat_id,from_id,action
T UpdateChatParticipants 7761198 participants
T UpdateUserStatus e5bdf8de user_id,status
T UpdateUserName a7848924 user_id,first_name,last_name,usernames
T UpdateNewAuthorization 8951abef hash,date,device,location,unconfirmed
T UpdateNewEncryptedMessage 12bcbd9a message,qts
T UpdateEncryptedChatTyping 1710f156 chat_id
T UpdateEncryption b4a2e88d chat,date
T UpdateEncryptedMessagesRead 38fe25b7 chat_id,max_date,date
T UpdateChatParticipantAdd 3dda5451 chat_id,user_id,inviter_id,date,version
T UpdateChatParticipantDelete e32f3d77 chat_id,user_id,version
T UpdateDcOptions 8e5e9873 dc_options
T UpdateNotifySettings bec268ef peer,notify_settings
T UpdateServiceNotification ebe46819 type,message,media,entities,inbox_date,popup,invert_media
T UpdatePrivacy ee3b272a key,rules
T UpdateUserPhone 5492a13 user_id,phone
T UpdateReadHistoryInbox 9e84bc99 peer,max_id,still_unread_count,pts,pts_count,folder_id,top_msg_id
T UpdateReadHistoryOutbox 2f2f21bf peer,max_id,pts,pts_count
T UpdateWebPage 7f891213 webpage,pts,pts_count
T UpdateReadMessagesContents f8227181 messages,pts,pts_count,date
T UpdateChannelTooLong 108d941f channel_id,pts
T UpdateChannel 635b4c09 channel_id
T UpdateNewChannelMessage 62ba04d9 message,pts,pts_count
T UpdateReadChannelInbox 922e6e10 channel_id,max_id,still_unread_count,pts,folder_id
T UpdateDeleteChannelMessages c32d5b12 channel_id,messages,pts,pts_count
T UpdateChannelMessageViews f226ac08 channel_id,id,views
T UpdateChatParticipantAdmin d7ca61a2 chat_id,user_id,is_admin,version
T UpdateNewStickerSet 688a30aa stickerset
T UpdateStickerSetsOrder bb2d201 order,masks,emojis
T UpdateStickerSets 31c24808 masks,emojis
T UpdateSavedGifs 9375341e 
T UpdateBotInlineQuery 496f379c query_id,user_id,query,offset,geo,peer_type
T UpdateBotInlineSend 12f12a07 user_id,query,id,geo,msg_id
T UpdateEditChannelMessage 1b3f4df7 message,pts,pts_count
T UpdateBotCallbackQuery b9cfc48d query_id,user_id,peer,msg_id,chat_instance,data,game_short_name
T UpdateEditMessage e40370a3 message,pts,pts_count
T UpdateInlineBotCallbackQuery 691e9052 query_id,user_id,msg_id,chat_instance,data,game_short_name
T UpdateReadChannelOutbox b75f99a9 channel_id,max_id
T UpdateDraftMessage edfc111e peer,draft,top_msg_id,saved_peer_id
T UpdateReadFeaturedStickers 571d2742 
T UpdateRecentStickers 9a422c20 
T UpdateConfig a229dd06 
T UpdatePtsChanged 3354678f 
T UpdateChannelWebPage 2f2ba99f channel_id,webpage,pts,pts_count
T UpdateDialogPinned 6e6fe51c peer,folder_id,pinned
T UpdatePinnedDialogs fa0f3ca2 folder_id,order
T UpdateBotWebhookJSON 8317c0c3 data
T UpdateBotWebhookJSONQuery 9b9240a6 query_id,data,timeout
T UpdateBotShippingQuery b5aefd7d query_id,user_id,payload,shipping_address
T UpdateBotPrecheckoutQuery 8caa9a96 query_id,user_id,payload,currency,total_amount,info,shipping_option_id
T UpdatePhoneCall ab0f6b1e phone_call
T UpdateLangPackTooLong 46560264 lang_code
T UpdateLangPack 56022f4d difference
T UpdateFavedStickers e511996d 
T UpdateChannelReadMessagesContents 25f324f7 channel_id,messages,top_msg_id,saved_peer_id
T UpdateContactsReset 7084a7be 
T UpdateChannelAvailableMessages b23fc698 channel_id,available_min_id
T UpdateDialogUnreadMark b658f23e peer,saved_peer_id,unread
T UpdateMessagePoll d64c522b poll_id,results,peer,msg_id,top_msg_id,poll
T UpdateChatDefaultBannedRights 54c01850 peer,default_banned_rights,version
T UpdateFolderPeers 19360dc0 folder_peers,pts,pts_count
T UpdatePeerSettings 6a7e7366 peer,settings
T UpdatePeerLocated b4afcfb0 peers
T UpdateNewScheduledMessage 39a51dfb message
T UpdateDeleteScheduledMessages f2a71983 peer,messages,sent_messages
T UpdateTheme 8216fba3 theme
T UpdateGeoLiveViewed 871fb939 peer,msg_id
T UpdateLoginToken 564fe691 
T UpdateMessagePollVote 7699f014 poll_id,peer,options,positions,qts
T UpdateDialogFilter 26ffde7d id,filter
T UpdateDialogFilterOrder a5d72105 order
T UpdateDialogFilters 3504914f 
T UpdatePhoneCallSignalingData 2661bf09 phone_call_id,data
T UpdateChannelMessageForwards d29a27f4 channel_id,id,forwards
T UpdateReadChannelDiscussionInbox d6b19546 channel_id,top_msg_id,read_max_id,broadcast_id,broadcast_post
T UpdateReadChannelDiscussionOutbox 695c9e7c channel_id,top_msg_id,read_max_id
T UpdatePeerBlocked ebe07752 peer_id,blocked,blocked_my_stories_from
T UpdateChannelUserTyping 8c88c923 channel_id,from_id,action,top_msg_id
T UpdatePinnedMessages ed85eab5 peer,messages,pts,pts_count,pinned
T UpdatePinnedChannelMessages 5bb98608 channel_id,messages,pts,pts_count,pinned
T UpdateChat f89a6a4e chat_id
T UpdateGroupCallParticipants f2ebdb4e call,participants,version
T UpdateGroupCall 9d2216e0 call,peer,live_story
T UpdatePeerHistoryTTL bb9bb9a5 peer,ttl_period
T UpdateChatParticipant d087663a chat_id,date,actor_id,user_id,qts,prev_participant,new_participant,invite
T UpdateChannelParticipant 985d3abb channel_id,date,actor_id,user_id,qts,prev_participant,new_participant,invite,via_chatlist
T UpdateBotStopped c4870a49 user_id,date,stopped,qts
T UpdateGroupCallConnection b783982 params,presentation
T UpdateBotCommands 4d712f2e peer,bot_id,commands
T UpdatePendingJoinRequests 7063c3db peer,requests_pending,recent_requesters
T UpdateBotChatInviteRequester 7cb34d79 peer,date,user_id,about,invite,qts,query_id
T UpdateMessageReactions 1e297bfa peer,msg_id,reactions,top_msg_id,saved_peer_id
T UpdateAttachMenuBots 17b7a20b 
T UpdateWebViewResultSent 1592b79d query_id
T UpdateBotMenuButton 14b85813 bot_id,button
T UpdateSavedRingtones 74d8be99 
T UpdateTranscribedAudio 84cd5a peer,msg_id,transcription_id,text,pending
T UpdateReadFeaturedEmojiStickers fb4c496c 
T UpdateUserEmojiStatus 28373599 user_id,emoji_status
T UpdateRecentEmojiStatuses 30f443db 
T UpdateRecentReactions 6f7863f4 
T UpdateMoveStickerSetToTop 86fccf85 stickerset,masks,emojis
T UpdateMessageExtendedMedia d5a41724 peer,msg_id,extended_media
T UpdateUser 20529438 user_id
T UpdateAutoSaveSettings ec05b097 
T UpdateStory 75b3b798 peer,story
T UpdateReadStories f74e932b peer,max_id
T UpdateStoryID 1bf335b9 id,random_id
T UpdateStoriesStealthMode 2c084dc1 stealth_mode
T UpdateSentStoryReaction 7d627683 peer,story_id,reaction
T UpdateBotChatBoost 904dd49c peer,boost,qts
T UpdateChannelViewForumAsMessages 7b68920 channel_id,enabled
T UpdatePeerWallpaper ae3f101d peer,wallpaper,wallpaper_overridden
T UpdateBotMessageReaction ac21d3ce peer,msg_id,date,actor,old_reactions,new_reactions,qts
T UpdateBotMessageReactions 9cb7759 peer,msg_id,date,reactions,qts
T UpdateSavedDialogPinned aeaf9e74 peer,pinned
T UpdatePinnedSavedDialogs 686c85a6 order
T UpdateSavedReactionTags 39c67432 
T UpdateSmsJob f16269d4 job_id
T UpdateQuickReplies f9470ab2 quick_replies
T UpdateNewQuickReply f53da717 quick_reply
T UpdateDeleteQuickReply 53e6f1ec shortcut_id
T UpdateQuickReplyMessage 3e050d0f message
T UpdateDeleteQuickReplyMessages 566fe7cd shortcut_id,messages
T UpdateBotBusinessConnect 8ae5c97a connection,qts
T UpdateBotNewBusinessMessage 9ddb347c connection_id,message,qts,reply_to_message
T UpdateBotEditBusinessMessage 7df587c connection_id,message,qts,reply_to_message
T UpdateBotDeleteBusinessMessage a02a982e connection_id,peer,messages,qts
T UpdateNewStoryReaction 1824e40b story_id,peer,reaction
T UpdateStarsBalance 4e80a379 balance
T UpdateBusinessBotCallbackQuery 1ea2fda7 query_id,user_id,connection_id,message,chat_instance,reply_to_message,data
T UpdateStarsRevenueStatus a584b019 peer,status
T UpdateBotPurchasedPaidMedia 283bd312 user_id,payload,qts
T UpdatePaidReactionPrivacy 8b725fce private
T UpdateSentPhoneCode 504aa18f sent_code
T UpdateGroupCallChainBlocks a477288f call,sub_chain_id,blocks,next_offset
T UpdateReadMonoForumInbox 77b0e372 channel_id,saved_peer_id,read_max_id
T UpdateReadMonoForumOutbox a4a79376 channel_id,saved_peer_id,read_max_id
T UpdateMonoForumNoPaidException 9f812b08 channel_id,saved_peer_id,exception
T UpdateGroupCallMessage d8326f0d call,message
T UpdateGroupCallEncryptedMessage c957a766 call,from_id,encrypted_message
T UpdatePinnedForumTopic 683b2c52 peer,topic_id,pinned
T UpdatePinnedForumTopics def143d0 peer,order
T UpdateDeleteGroupCallMessages 3e85e92c call,messages
T UpdateStarGiftAuctionState 48e246c2 gift_id,state
T UpdateStarGiftAuctionUserState dc58f31e gift_id,user_state
T UpdateEmojiGameInfo fb9c547a info
T UpdateStarGiftCraftFail ac072444 
T UpdateChatParticipantRank bd8367b9 chat_id,user_id,rank,version
T UpdateManagedBot 4880ed9a user_id,bot_id,qts
T UpdateBotGuestChatQuery cdd4093d query_id,message,qts,reference_messages
T UpdateAiComposeTones 8c0f91fb 
T UpdateJoinChatWebViewDecision bdac7e70 peer,query_id,result
T UpdateNewBotConnection b22083a6 bot_id,date,device,location,confirmed
T UpdateWebBrowserSettings c39a2ade open_external_browser,display_close_button
T UpdateWebBrowserException 140502d1 exception,open_external_browser,delete
T UpdateNewEphemeralMessage 20bcbba1 message
T UpdateDeleteEphemeralMessages 56dbfcf8 peer,ids
T UpdateEditEphemeralMessage 4bbb8f01 message
T UpdateEphemeralBotCallbackQuery 7c1079d6 query_id,user_id,msg_id,data,message,peer,chat_instance
T UpdateBotStarsSubscription 6c0d8e23 user_id,payload,qts,canceled,payment_failed,restored
T UpdateWalletState 6ac3f2aa state
T UpdateSentWalletTransaction b1434d4a msg_hash,transaction,gasless
T UpdateWalletGaslessInfo a8ae1cac left,reset_at,min_amount,relayer_address,available
T UpdateWalletTonConnectSession 50a38e0e session
T UpdateWalletTonConnectPendingDisconnect d1ee8199 session_ids
T UpdateEditForumTopic 2366665c peer,topic_id,title,icon_emoji_id,closed,hidden
T UpdateBotWidgetQuery b373fe68 query_id,query_type,user_id,peer,msg_id,chat_instance,chat_type,data,widget_id,wallet_card
T UpdateInlineBotWidgetQuery a5f07e08 query_id,query_type,user_id,inline_message_id,chat_instance,chat_type,data,widget_id,wallet_card
T UpdateBotWidgetCopyQuery fa89bef7 query_id,query_type,user_id,data,widget_id,wallet_card
T UpdateMessageWidgetData bbb078dd peer,msg_id,pts,pts_count,public_data,public_data_hash,chat_data
T UpdateTranscribedAudioFile 734c2e7b transcription_id,text,pending
N updates State a56c2a3e pts,qts,date,seq,unread_count
N updates DifferenceEmpty 5d75a138 date,seq
N updates Difference f49ca0 new_messages,new_encrypted_messages,other_updates,chats,users,state
N updates DifferenceSlice a8fb1981 new_messages,new_encrypted_messages,other_updates,chats,users,intermediate_state
N updates DifferenceTooLong 4afe8f6d pts
T UpdatesTooLong e317af7e 
T UpdateShortMessage 313bc7f8 id,user_id,message,pts,pts_count,date,fwd_from,via_bot_id,reply_to,entities,ttl_period,out,mentioned,media_unread,silent
T UpdateShortChatMessage 4d6deea5 id,from_id,chat_id,message,pts,pts_count,date,fwd_from,via_bot_id,reply_to,entities,ttl_period,out,mentioned,media_unread,silent
T UpdateShort 78d4dec1 update,date
T UpdatesCombined 725b04c3 updates,users,chats,date,seq_start,seq
T Updates 74ae4240 updates,users,chats,date,seq
T UpdateShortSentMessage 9015e101 id,pts,pts_count,date,media,entities,ttl_period,out
N photos Photos 8dca6aa5 photos,users
N photos PhotosSlice 15051f54 count,photos,users
N photos Photo 20212ca8 photo,users
N upload File 96a18d5 type,mtime,bytes
N upload FileCdnRedirect f18cda44 dc_id,file_token,encryption_key,encryption_iv,file_hashes
T DcOption 18b7a10d id,ip_address,port,secret,ipv6,media_only,tcpo_only,cdn,static,this_port_only
T Config cc1a241e date,expires,test_mode,this_dc,dc_options,dc_txt_domain_name,chat_size_max,megagroup_size_max,forwarded_count_max,online_update_period_ms,offline_blur_timeout_ms,offline_idle_timeout_ms,online_cloud_timeout_ms,notify_cloud_delay_ms,notify_default_delay_ms,push_chat_period_ms,push_chat_limit,edit_time_limit,revoke_time_limit,revoke_pm_time_limit,rating_e_decay,stickers_recent_limit,channels_read_media_period,call_receive_timeout_ms,call_ring_timeout_ms,call_connect_timeout_ms,call_packet_timeout_ms,me_url_prefix,caption_length_max,message_length_max,webfile_dc_id,tmp_sessions,autoupdate_url_prefix,gif_search_username,venue_search_username,img_search_username,static_maps_provider,suggested_lang_code,lang_pack_version,base_lang_pack_version,reactions_default,autologin_token,default_p2p_contacts,preload_featured_stickers,revoke_pm_inbox,blocked_mode,force_try_ipv6
T NearestDc 8e1a1775 country,this_dc,nearest_dc
N help AppUpdate ccbbce30 id,version,text,entities,document,url,sticker,can_not_skip
N help NoAppUpdate c45a6536 
N help InviteText 18cb9f78 message
T EncryptedChatEmpty ab7ec0a0 id
T EncryptedChatWaiting 66b25953 id,access_hash,date,admin_id,participant_id
T EncryptedChatRequested 48f1d94c id,access_hash,date,admin_id,participant_id,g_a,folder_id
T EncryptedChat 61f0d4c7 id,access_hash,date,admin_id,participant_id,g_a_or_b,key_fingerprint
T EncryptedChatDiscarded 1e1c7c45 id,history_deleted
T InputEncryptedChat f141b5e1 chat_id,access_hash
T EncryptedFileEmpty c21f497e 
T EncryptedFile a8008cd8 id,access_hash,size,dc_id,key_fingerprint
T InputEncryptedFileEmpty 1837c364 
T InputEncryptedFileUploaded 64bd0306 id,parts,md5_checksum,key_fingerprint
T InputEncryptedFile 5a17b5e5 id,access_hash
T InputEncryptedFileBigUploaded 2dc173c8 id,parts,key_fingerprint
T EncryptedMessage ed18c118 random_id,chat_id,date,bytes,file
T EncryptedMessageService 23734b06 random_id,chat_id,date,bytes
N messages DhConfigNotModified c0e24635 random
N messages DhConfig 2c221edd g,p,version,random
N messages SentEncryptedMessage 560f8935 date
N messages SentEncryptedFile 9493ff32 date,file
T InputDocumentEmpty 72f0eaae 
T InputDocument 1abfb575 id,access_hash,file_reference
T DocumentEmpty 36f8c871 id
T Document 8fd4c4d8 id,access_hash,file_reference,date,mime_type,size,dc_id,attributes,thumbs,video_thumbs
N help Support 17c6b5f6 phone_number,user
T NotifyPeer 9fd40bd8 peer
T NotifyUsers b4c83b4c 
T NotifyChats c007cec3 
T NotifyBroadcasts d612e8ef 
T NotifyForumTopic 226e6308 peer,top_msg_id
T NotifyCommunity be376999 community_id
T SendMessageTypingAction 16bf744e 
T SendMessageCancelAction fd5ec8f5 
T SendMessageRecordVideoAction a187d66f 
T SendMessageUploadVideoAction e9763aec progress
T SendMessageRecordAudioAction d52f73f7 
T SendMessageUploadAudioAction f351d7ab progress
T SendMessageUploadPhotoAction d1d34a26 progress
T SendMessageUploadDocumentAction aa0cd9e4 progress
T SendMessageGeoLocationAction 176f8ba1 
T SendMessageChooseContactAction 628cbc6f 
T SendMessageGamePlayAction dd6a8f48 
T SendMessageRecordRoundAction 88f27fbc 
T SendMessageUploadRoundAction 243e1c66 progress
T SpeakingInGroupCallAction d92c2285 
T SendMessageHistoryImportAction dbda9246 progress
T SendMessageChooseStickerAction b05ac6b1 
T SendMessageEmojiInteraction 25972bcb emoticon,msg_id,interaction
T SendMessageEmojiInteractionSeen b665902e emoticon
T SendMessageTextDraftAction 3630b85a random_id,text,can_stop,keep_on_stop
T InputSendMessageRichMessageDraftAction a937c7be random_id,rich_message,can_stop,keep_on_stop
T SendMessageRichMessageDraftAction 52564893 random_id,rich_message,can_stop,keep_on_stop
T SendMessageStopDraftAction fbf902b0 random_id
N contacts Found b3134d9d my_results,results,chats,users
T InputPrivacyKeyStatusTimestamp 4f96cb18 
T InputPrivacyKeyChatInvite bdfb0426 
T InputPrivacyKeyPhoneCall fabadc5f 
T InputPrivacyKeyPhoneP2P db9e70d2 
T InputPrivacyKeyForwards a4dd4c08 
T InputPrivacyKeyProfilePhoto 5719bacc 
T InputPrivacyKeyPhoneNumber 352dafa 
T InputPrivacyKeyAddedByPhone d1219bdd 
T InputPrivacyKeyVoiceMessages aee69d68 
T InputPrivacyKeyAbout 3823cc40 
T InputPrivacyKeyBirthday d65a11cc 
T InputPrivacyKeyStarGiftsAutoSave e1732341 
T InputPrivacyKeyNoPaidMessages bdc597b4 
T InputPrivacyKeySavedMusic 4dbe9226 
T PrivacyKeyStatusTimestamp bc2eab30 
T PrivacyKeyChatInvite 500e6dfa 
T PrivacyKeyPhoneCall 3d662b7b 
T PrivacyKeyPhoneP2P 39491cc8 
T PrivacyKeyForwards 69ec56a3 
T PrivacyKeyProfilePhoto 96151fed 
T PrivacyKeyPhoneNumber d19ae46d 
T PrivacyKeyAddedByPhone 42ffd42b 
T PrivacyKeyVoiceMessages 697f414 
T PrivacyKeyAbout a486b761 
T PrivacyKeyBirthday 2000a518 
T PrivacyKeyStarGiftsAutoSave 2ca4fdf8 
T PrivacyKeyNoPaidMessages 17d348d2 
T PrivacyKeySavedMusic ff7a571b 
T InputPrivacyValueAllowContacts d09e07b 
T InputPrivacyValueAllowAll 184b35ce 
T InputPrivacyValueAllowUsers 131cc67f users
T InputPrivacyValueDisallowContacts ba52007 
T InputPrivacyValueDisallowAll d66b66c9 
T InputPrivacyValueDisallowUsers 90110467 users
T InputPrivacyValueAllowChatParticipants 840649cf chats
T InputPrivacyValueDisallowChatParticipants e94f0f86 chats
T InputPrivacyValueAllowCloseFriends 2f453e49 
T InputPrivacyValueAllowPremium 77cdc9f1 
T InputPrivacyValueAllowBots 5a4fcce5 
T InputPrivacyValueDisallowBots c4e57915 
T PrivacyValueAllowContacts fffe1bac 
T PrivacyValueAllowAll 65427b82 
T PrivacyValueAllowUsers b8905fb2 users
T PrivacyValueDisallowContacts f888fa1a 
T PrivacyValueDisallowAll 8b73e763 
T PrivacyValueDisallowUsers e4621141 users
T PrivacyValueAllowChatParticipants 6b134e8e chats
T PrivacyValueDisallowChatParticipants 41c87565 chats
T PrivacyValueAllowCloseFriends f7e8d89b 
T PrivacyValueAllowPremium ece9814b 
T PrivacyValueAllowBots 21461b5d 
T PrivacyValueDisallowBots f6a5f82f 
N account PrivacyRules 50a04e45 rules,chats,users
T AccountDaysTTL b8d0afdf days
T DocumentAttributeImageSize 6c37c15c w,h
T DocumentAttributeAnimated 11b58939 
T DocumentAttributeSticker 6319d612 alt,stickerset,mask_coords,mask
T DocumentAttributeVideo 43c57c48 duration,w,h,preload_prefix_size,video_start_ts,video_codec,round_message,supports_streaming,nosound
T DocumentAttributeAudio 9852f9c6 duration,title,performer,waveform,voice
T DocumentAttributeFilename 15590068 file_name
T DocumentAttributeHasStickers 9801d2f7 
T DocumentAttributeCustomEmoji fd149899 alt,stickerset,free,text_color
N messages StickersNotModified f1749a22 
N messages Stickers 30a6ec7e hash,stickers
T StickerPack 12b299d4 emoticon,documents
N messages AllStickersNotModified e86602c3 
N messages AllStickers cdbbcebb hash,sets
N messages AffectedMessages 84d19185 pts,pts_count
T WebPageEmpty 211a1788 id,url
T WebPagePending b0d13e47 id,date,url
T WebPage e89c45b2 id,url,display_url,hash,type,site_name,title,description,photo,embed_url,embed_type,embed_width,embed_height,duration,author,document,cached_page,attributes,has_large_media,video_cover_photo
T WebPageNotModified 7311ca11 cached_page_views
T Authorization ad01d61d hash,device_model,platform,system_version,api_id,app_name,app_version,date_created,date_active,ip,country,region,current,official_app,password_pending,encrypted_requests_disabled,call_requests_disabled,unconfirmed
N account Authorizations 4bff8ea0 authorization_ttl_days,authorizations
N account Password 957b50fb new_algo,new_secure_algo,secure_random,current_algo,srp_B,srp_id,hint,email_unconfirmed_pattern,pending_reset_date,login_email_pattern,has_recovery,has_secure_values,has_password
N account PasswordSettings 9a5c33e5 email,secure_settings
N account PasswordInputSettings c23727c9 new_algo,new_password_hash,hint,email,new_secure_settings
N auth PasswordRecovery 137948a5 email_pattern
T ReceivedNotifyMessage a384b779 id,flags
T ChatInviteExported a22cbd96 link,admin_id,date,start_date,expire_date,usage_limit,usage,requested,subscription_expired,title,subscription_pricing,revoked,permanent,request_needed
T ChatInvitePublicJoinRequests ed107ab7 
T ChatInviteAlready 5a686d7c chat
T ChatInvite 5c9d3702 title,photo,participants_count,color,about,participants,subscription_pricing,subscription_form_id,bot_verification,channel,broadcast,public,megagroup,request_needed,verified,scam,fake,can_refulfill_subscription
T ChatInvitePeek 61695cb0 chat,expires
T InputStickerSetEmpty ffb62b95 
T InputStickerSetID 9de7a269 id,access_hash
T InputStickerSetShortName 861cc8a0 short_name
T InputStickerSetAnimatedEmoji 28703c8 
T InputStickerSetDice e67f520e emoticon
T InputStickerSetAnimatedEmojiAnimations cde3739 
T InputStickerSetPremiumGifts c88b3b02 
T InputStickerSetEmojiGenericAnimations 4c4d4ce 
T InputStickerSetEmojiDefaultStatuses 29d0f5ee 
T InputStickerSetEmojiDefaultTopicIcons 44c1f8e9 
T InputStickerSetEmojiChannelDefaultStatuses 49748553 
T InputStickerSetTonGifts 1cf671a0 
T StickerSet 2dd14edc id,access_hash,title,short_name,count,hash,installed_date,thumbs,thumb_dc_id,thumb_version,thumb_document_id,archived,official,masks,emojis,text_color,channel_emoji_status,creator
N messages StickerSet 6e153f16 set,packs,keywords,documents
N messages StickerSetNotModified d3f924eb 
T BotCommand 9852d6d2 command,description,ephemeral
T BotInfo 4d8a0299 user_id,description,description_photo,description_document,commands,menu_button,privacy_policy_url,app_settings,verifier_settings,has_preview_medias
T KeyboardButton 2f67a72f text,type,style
T KeyboardButtonRow 77608b83 buttons
T ReplyKeyboardHide a03e5b85 selective
T ReplyKeyboardForceReply 86b40b08 placeholder,single_use,selective
T ReplyKeyboardMarkup 85dd99d1 rows,placeholder,resize,single_use,selective,persistent,force_reply
T ReplyInlineMarkup b2b15770 rows,force_reply
T MessageEntityUnknown bb92ba95 offset,length
T MessageEntityMention fa04579d offset,length
T MessageEntityHashtag 6f635b0d offset,length
T MessageEntityBotCommand 6cef8ac7 offset,length
T MessageEntityUrl 6ed02538 offset,length
T MessageEntityEmail 64e475c2 offset,length
T MessageEntityBold bd610bc9 offset,length
T MessageEntityItalic 826f8b60 offset,length
T MessageEntityCode 28a20571 offset,length
T MessageEntityPre 73924be0 offset,length,language
T MessageEntityTextUrl 76a6d327 offset,length,url
T MessageEntityMentionName dc7b1140 offset,length,user_id
T InputMessageEntityMentionName 208e68c9 offset,length,user_id
T MessageEntityPhone 9b69e34b offset,length
T MessageEntityCashtag 4c4e743f offset,length
T MessageEntityUnderline 9c4e7e8b offset,length
T MessageEntityStrike bf0693d4 offset,length
T MessageEntityBankCard 761e6af4 offset,length
T MessageEntitySpoiler 32ca960f offset,length
T MessageEntityCustomEmoji c8cf05f8 offset,length,document_id
T MessageEntityBlockquote f1ccaaac offset,length,collapsed
T MessageEntityFormattedDate 904ac7c7 offset,length,date,relative,short_time,long_time,short_date,long_date,day_of_week
T MessageEntityDiffInsert 71777116 offset,length
T MessageEntityDiffReplace c6c1e5a7 offset,length,old_text
T MessageEntityDiffDelete 652c1c5 offset,length
T MessageEntityTonAddress fdabbfcd offset,length
T InputChannelEmpty ee8c1e86 
T InputChannel f35aec28 channel_id,access_hash
T InputChannelFromMessage 5b934f9d peer,msg_id,channel_id
N contacts ResolvedPeer 7f077ad9 peer,chats,users
T MessageRange ae30253 min_id,max_id
N updates ChannelDifferenceEmpty 3e11affb pts,timeout,final
N updates ChannelDifferenceTooLong a4bcc6fe dialog,messages,chats,users,timeout,final
N updates ChannelDifference 2064674e pts,new_messages,other_updates,chats,users,timeout,final
T ChannelMessagesFilterEmpty 94d42ee7 
T ChannelMessagesFilter cd77d957 ranges,exclude_new_messages
T ChannelParticipant 1bd54456 user_id,date,subscription_until_date,rank
T ChannelParticipantSelf a9478a1a user_id,inviter_id,date,subscription_until_date,rank,via_request
T ChannelParticipantCreator 2fe601d3 user_id,admin_rights,rank
T ChannelParticipantAdmin 34c3bb53 user_id,promoted_by,date,admin_rights,inviter_id,rank,can_edit,self
T ChannelParticipantBanned d5f0ad91 peer,kicked_by,date,banned_rights,rank,left
T ChannelParticipantLeft 1b03f006 peer
T ChannelParticipantsRecent de3f3c79 
T ChannelParticipantsAdmins b4608969 
T ChannelParticipantsKicked a3b54985 q
T ChannelParticipantsBots b0d1865b 
T ChannelParticipantsBanned 1427a5e1 q
T ChannelParticipantsSearch 656ac4b q
T ChannelParticipantsContacts bb6ae88d q
T ChannelParticipantsMentions e04b5ceb q,top_msg_id
N channels ChannelParticipants 9ab0feaf count,participants,chats,users
N channels ChannelParticipantsNotModified f0173fe9 
N channels ChannelParticipant dfb80317 participant,chats,users
N help TermsOfService 780a0310 id,text,entities,min_age_confirm,popup
N messages SavedGifsNotModified e8025ca2 
N messages SavedGifs 84a02a0d hash,gifs
T InputBotInlineMessageMediaAuto 3380c786 message,entities,reply_markup,invert_media
T InputBotInlineMessageText 3dcd7a87 message,entities,reply_markup,no_webpage,invert_media
T InputBotInlineMessageMediaGeo 96929a85 geo_point,heading,period,proximity_notification_radius,reply_markup
T InputBotInlineMessageMediaVenue 417bbf11 geo_point,title,address,provider,venue_id,venue_type,reply_markup
T InputBotInlineMessageMediaContact a6edbffd phone_number,first_name,last_name,vcard,reply_markup
T InputBotInlineMessageGame 4b425864 reply_markup
T InputBotInlineMessageMediaInvoice d7e78225 title,description,invoice,payload,provider,provider_data,photo,reply_markup
T InputBotInlineMessageMediaWebPage bddcc510 message,url,entities,reply_markup,invert_media,force_large_media,force_small_media,optional
T InputBotInlineMessageRichMessage b43df56c rich_message,reply_markup
T InputBotInlineMessageWidget f597a3f0 width,height,html,message,public_data,chat_data,reply_markup,entities,allow_queries,shared_widget,invert_media
T InputBotInlineMessageWidgetId fe8b792b widget_id,message,chat_data,reply_markup,entities,invert_media
T InputBotInlineResult 88bf9319 id,type,send_message,title,description,url,thumb,content
T InputBotInlineResultPhoto a8d864a7 id,type,photo,send_message
T InputBotInlineResultDocument fff8fdc4 id,type,document,send_message,title,description
T InputBotInlineResultGame 4fa417f2 id,short_name,send_message
T BotInlineMessageMediaAuto 764cf810 message,entities,reply_markup,invert_media
T BotInlineMessageText 8c7f65e2 message,entities,reply_markup,no_webpage,invert_media
T BotInlineMessageMediaGeo 51846fd geo,heading,period,proximity_notification_radius,reply_markup
T BotInlineMessageMediaVenue 8a86659c geo,title,address,provider,venue_id,venue_type,reply_markup
T BotInlineMessageMediaContact 18d1cdc2 phone_number,first_name,last_name,vcard,reply_markup
T BotInlineMessageMediaInvoice 354a9b09 title,description,currency,total_amount,photo,reply_markup,shipping_address_requested,test
T BotInlineMessageMediaWebPage 809ad9a6 message,url,entities,reply_markup,invert_media,force_large_media,force_small_media,manual,safe
T BotInlineMessageRichMessage a617e7b rich_message,reply_markup
T BotInlineMessageWidget baa17834 width,height,payload,message,public_data,public_data_hash,chat_data,reply_markup,widget_id,entities,invert_media
T BotInlineResult 11965f3a id,type,send_message,title,description,url,thumb,content
T BotInlineMediaResult 17db940b id,type,send_message,photo,document,title,description
N messages BotResults e021f2f6 query_id,results,cache_time,users,next_offset,switch_pm,switch_webview,gallery
T ExportedMessageLink 5dab1af4 link,html
T MessageFwdHeader 4e4df4bb date,from_id,from_name,channel_post,post_author,saved_from_peer,saved_from_msg_id,saved_from_id,saved_from_name,saved_date,psa_type,imported,saved_out
N auth CodeTypeSms 72a3158c 
N auth CodeTypeCall 741cd3e3 
N auth CodeTypeFlashCall 226ccefb 
N auth CodeTypeMissedCall d61ad6ee 
N auth CodeTypeFragmentSms 6ed998c 
N auth SentCodeTypeApp 3dbb5986 length
N auth SentCodeTypeSms c000bba2 length
N auth SentCodeTypeCall 5353e5a7 length
N auth SentCodeTypeFlashCall ab03c6d9 pattern
N auth SentCodeTypeMissedCall 82006484 prefix,length
N auth SentCodeTypeEmailCode f450f59b email_pattern,length,reset_available_period,reset_pending_date,apple_signin_allowed,google_signin_allowed
N auth SentCodeTypeSetUpEmailRequired a5491dea apple_signin_allowed,google_signin_allowed
N auth SentCodeTypeFragmentSms d9565c39 url,length
N auth SentCodeTypeFirebaseSms 9fd736 length,nonce,play_integrity_project_id,play_integrity_nonce,receipt,push_timeout
N auth SentCodeTypeSmsWord a416ac81 beginning
N auth SentCodeTypeSmsPhrase b37794af beginning
N messages BotCallbackAnswer 36585ea4 cache_time,message,url,alert,has_url,native_ui
N messages MessageEditData 26b5dde6 caption
T InputBotInlineMessageID 890c3d89 dc_id,id,access_hash
T InputBotInlineMessageID64 b6d915d7 dc_id,owner_id,id,access_hash
T InlineBotSwitchPM 3c20629f text,start_param
N messages PeerDialogs 3371c354 dialogs,messages,chats,users,state
T TopPeer edcdc05b peer,rating
T TopPeerCategoryBotsPM ab661b5b 
T TopPeerCategoryBotsInline 148677e2 
T TopPeerCategoryCorrespondents 637b7ed 
T TopPeerCategoryGroups bd17a14a 
T TopPeerCategoryChannels 161d9628 
T TopPeerCategoryPhoneCalls 1e76a78c 
T TopPeerCategoryForwardUsers a8406ca9 
T TopPeerCategoryForwardChats fbeec0f0 
T TopPeerCategoryBotsApp fd9e7bec 
T TopPeerCategoryBotsGuestChat 6c24f3dd 
T TopPeerCategoryPeers fb834291 category,count,peers
N contacts TopPeersNotModified de266ef5 
N contacts TopPeers 70b772a8 categories,chats,users
N contacts TopPeersDisabled b52c939d 
T DraftMessageEmpty 1b0c841a date
T DraftMessage 60fe3294 message,date,reply_to,entities,media,effect,suggested_post,rich_message,no_webpage,invert_media
N messages FeaturedStickersNotModified c6dc0c66 count
N messages FeaturedStickers be382906 hash,count,sets,unread,premium
N messages RecentStickersNotModified b17f890 
N messages RecentStickers 88d37c56 hash,packs,stickers,dates
N messages ArchivedStickers 4fcba9c8 count,sets
N messages StickerSetInstallResultSuccess 38641628 
N messages StickerSetInstallResultArchive 35e410a8 sets
T StickerSetCovered 6410a5d2 set,cover
T StickerSetMultiCovered 3407e51b set,covers
T StickerSetFullCovered 40d13c0e set,packs,keywords,documents
T StickerSetNoCovered 77b15d1c set
T MaskCoords aed6dbb2 n,x,y,zoom
T InputStickeredMediaPhoto 4a992157 id
T InputStickeredMediaDocument 438865b id
T Game bdf9653b id,access_hash,short_name,title,description,photo,document
T InputGameID 32c3e77 id,access_hash
T InputGameShortName c331e80a bot_id,short_name
T HighScore 73a379eb pos,user_id,score
N messages HighScores 9a3bfd99 scores,users
T TextEmpty dc3d824f 
T TextPlain 744694e0 text
T TextBold 6724abc4 text
T TextItalic d912a59c text
T TextUnderline c12622c4 text
T TextStrike 9bf8bb95 text
T TextFixed 6c3f19b9 text
T TextUrl 3c2884c1 text,url,webpage_id
T TextEmail de5a0dd6 text,email
T TextConcat 7e6260d7 texts
T TextSubscript ed6a8504 text
T TextSuperscript c7fb5e01 text
T TextMarked 34b8621 text
T TextPhone 1ccb966a text,phone
T TextImage 81ccf4f document_id,w,h
T TextAnchor 35553762 text,name
T TextMath 9d2eac97 source
T TextCustomEmoji a26156c0 document_id,alt
T TextSpoiler 4c2a5d62 text
T TextMention cd24cf44 text
T TextHashtag 519524ea text
T TextBotCommand 2ff29d3 text
T TextCashtag 7b9e1801 text
T TextAutoUrl ac6a83aa text
T TextAutoEmail c556a45d text
T TextAutoPhone 24c26789 text
T TextBankCard b956812d text
T TextMentionName 1a9fbfc text,user_id
T TextDate a5b45e2b text,date,relative,short_time,long_time,short_date,long_date,day_of_week
T TextDiff 9686cb50 text,old_text
T TextButton afc79cd6 text,type,style
T TextTonAddress 3cd2a36a text
T PageBlockUnsupported 13567e8a 
T PageBlockTitle 70abc3fd text
T PageBlockSubtitle 8ffa9a1f text
T PageBlockAuthorDate baafe5e0 author,published_date
T PageBlockHeader bfd064ec text
T PageBlockSubheader f12bb6e1 text
T PageBlockParagraph 467a0766 text
T PageBlockPreformatted c070d93e text,language
T PageBlockFooter 48870999 text
T PageBlockDivider db20b188 
T PageBlockAnchor ce0d37b0 name
T PageBlockList e4e88011 items
T PageBlockBlockquote 66d1670b text,caption,collapsed
T PageBlockPullquote 4f4456d3 text,caption
T PageBlockPhoto 1759c560 photo_id,caption,url,webpage_id,spoiler
T PageBlockVideo 7c8fe7b6 video_id,caption,autoplay,loop,spoiler
T PageBlockCover 39f23300 cover
T PageBlockEmbed a8718dc5 caption,url,html,poster_photo_id,w,h,full_width,allow_scrolling
T PageBlockEmbedPost f259a80b url,webpage_id,author_photo_id,author,date,blocks,caption
T PageBlockCollage 65a0fa4d items,caption
T PageBlockSlideshow 31f9590 items,caption
T PageBlockChannel ef1751b5 channel
T PageBlockAudio 804361ea audio_id,caption
T PageBlockKicker 1e148390 text
T PageBlockTable bf4dea82 title,rows,bordered,striped,compact
T PageBlockOrderedList 1fd6f6c1 items,start,type,reversed
T PageBlockDetails 76768bed blocks,title,open
T PageBlockRelatedArticles 16115a96 title,articles
T PageBlockMap a44f3ef6 geo,zoom,w,h,caption
T PageBlockHeading1 baff072f text
T PageBlockHeading2 96b2aec text
T PageBlockHeading3 67e731ad text
T PageBlockHeading4 b532772b text
T PageBlockHeading5 dbbe6c6a text
T PageBlockHeading6 682a41a9 text
T PageBlockMath 59080c20 source
T PageBlockThinking 3c29a3e2 text
T InputPageBlockMap 574b617f geo,zoom,w,h,caption
T PageBlockBlockquoteBlocks e6e47c4 blocks,caption
T PageBlockButtonRow 6d640318 buttons,align_left,align_center,align_right
T PageBlockDocument 38fa3ba3 document_id,caption
T PhoneCallDiscardReasonMissed 85e42301 
T PhoneCallDiscardReasonDisconnect e095c1a0 
T PhoneCallDiscardReasonHangup 57adc690 
T PhoneCallDiscardReasonBusy faf7e8c9 
T PhoneCallDiscardReasonMigrateConferenceCall 9fbbf1f7 slug
T DataJSON 7d748d04 data
T LabeledPrice cb296bf8 label,amount
T Invoice 49ee584 currency,prices,max_tip_amount,suggested_tip_amounts,terms_url,subscription_period,test,name_requested,phone_requested,email_requested,shipping_address_requested,flexible,phone_to_provider,email_to_provider,recurring
T PaymentCharge ea02c27e id,provider_charge_id
T PostAddress 1e8caaeb street_line1,street_line2,city,state,country_iso2,post_code
T PaymentRequestedInfo 909c3f94 name,phone,email,shipping_address
T PaymentSavedCredentialsCard cdc27a1f id,title
T WebDocument 1c570ed1 url,access_hash,size,mime_type,attributes
T WebDocumentNoProxy f9c8bcc6 url,size,mime_type,attributes
T InputWebDocument 9bed434d url,size,mime_type,attributes
T InputWebFileLocation c239d686 url,access_hash
T InputWebFileGeoPointLocation 9f2221c9 geo_point,access_hash,w,h,zoom,scale
T InputWebFileAudioAlbumThumbLocation f46fe924 document,title,performer,small
N upload WebFile 21e753bc size,mime_type,file_type,mtime,bytes
N payments PaymentForm a0058751 form_id,bot_id,title,description,invoice,provider_id,url,users,photo,native_provider,native_params,additional_methods,saved_info,saved_credentials,can_save_credentials,password_missing
N payments PaymentFormStars 7bf6b15c form_id,bot_id,title,description,invoice,users,photo
N payments PaymentFormStarGift b425cfe1 form_id,invoice
N payments ValidatedRequestedInfo d1451883 id,shipping_options
N payments PaymentResult 4e5f810d updates
N payments PaymentVerificationNeeded d8411139 url
N payments PaymentReceipt 70c4fe03 date,bot_id,provider_id,title,description,invoice,currency,total_amount,credentials_title,users,photo,info,shipping,tip_amount
N payments PaymentReceiptStars dabbf83a date,bot_id,title,description,invoice,currency,total_amount,transaction_id,users,photo
N payments SavedInfo fb8fe43c saved_info,has_saved_credentials
T InputPaymentCredentialsSaved c10eb2cf id,tmp_password
T InputPaymentCredentials 3417d728 data,save
T InputPaymentCredentialsApplePay aa1c39f payment_data
T InputPaymentCredentialsGooglePay 8ac32801 payment_token
N account TmpPassword db64fd34 tmp_password,valid_until
T ShippingOption b6213cdf id,title,prices
T InputStickerSetItem 32da9e9c document,emoji,mask_coords,keywords
T InputPhoneCall 1e36fded id,access_hash
T PhoneCallEmpty 5366c915 id
T PhoneCallWaiting c5226f17 id,access_hash,date,admin_id,participant_id,protocol,receive_date,video
T PhoneCallRequested 14b0ed0c id,access_hash,date,admin_id,participant_id,g_a_hash,protocol,video
T PhoneCallAccepted 3660c311 id,access_hash,date,admin_id,participant_id,g_b,protocol,video
T PhoneCall 30535af5 id,access_hash,date,admin_id,participant_id,g_a_or_b,key_fingerprint,protocol,connections,start_date,custom_parameters,p2p_allowed,video,conference_supported
T PhoneCallDiscarded 50ca4de1 id,reason,duration,need_rating,need_debug,video
T PhoneConnection 9cc123c7 id,ip,ipv6,port,peer_tag,tcp
T PhoneConnectionWebrtc 635fe375 id,ip,ipv6,port,username,password,turn,stun
T PhoneCallProtocol fc878fc8 min_layer,max_layer,library_versions,udp_p2p,udp_reflector
N phone PhoneCall ec82e140 phone_call,users
N upload CdnFileReuploadNeeded eea8e46e request_token
N upload CdnFile a99fca4f bytes
T CdnPublicKey c982eaba dc_id,public_key
T CdnConfig 5725e40a public_keys
T LangPackString cad181f6 key,value
T LangPackStringPluralized 6c47ac9f key,other_value,zero_value,one_value,two_value,few_value,many_value
T LangPackStringDeleted 2979eeb2 key
T LangPackDifference f385c1f6 lang_code,from_version,version,strings
T LangPackLanguage eeca5ce3 name,native_name,lang_code,plural_code,strings_count,translated_count,translations_url,base_lang_code,official,rtl,beta
T ChannelAdminLogEventActionChangeTitle e6dfb825 prev_value,new_value
T ChannelAdminLogEventActionChangeAbout 55188a2e prev_value,new_value
T ChannelAdminLogEventActionChangeUsername 6a4afc38 prev_value,new_value
T ChannelAdminLogEventActionChangePhoto 434bd2af prev_photo,new_photo
T ChannelAdminLogEventActionToggleInvites 1b7907ae new_value
T ChannelAdminLogEventActionToggleSignatures 26ae0971 new_value
T ChannelAdminLogEventActionUpdatePinned e9e82c18 message
T ChannelAdminLogEventActionEditMessage 709b2405 prev_message,new_message
T ChannelAdminLogEventActionDeleteMessage 42e047bb message
T ChannelAdminLogEventActionParticipantJoin 183040d3 
T ChannelAdminLogEventActionParticipantLeave f89777f2 
T ChannelAdminLogEventActionParticipantInvite e31c34d8 participant
T ChannelAdminLogEventActionParticipantToggleBan e6d83d7e prev_participant,new_participant
T ChannelAdminLogEventActionParticipantToggleAdmin d5676710 prev_participant,new_participant
T ChannelAdminLogEventActionChangeStickerSet b1c3caa7 prev_stickerset,new_stickerset
T ChannelAdminLogEventActionTogglePreHistoryHidden 5f5c95f1 new_value
T ChannelAdminLogEventActionDefaultBannedRights 2df5fc0a prev_banned_rights,new_banned_rights
T ChannelAdminLogEventActionStopPoll 8f079643 message
T ChannelAdminLogEventActionChangeLinkedChat 50c7ac8 prev_value,new_value
T ChannelAdminLogEventActionChangeLocation e6b76ae prev_value,new_value
T ChannelAdminLogEventActionToggleSlowMode 53909779 prev_value,new_value
T ChannelAdminLogEventActionStartGroupCall 23209745 call
T ChannelAdminLogEventActionDiscardGroupCall db9f9140 call
T ChannelAdminLogEventActionParticipantMute f92424d2 participant
T ChannelAdminLogEventActionParticipantUnmute e64429c0 participant
T ChannelAdminLogEventActionToggleGroupCallSetting 56d6a247 join_muted
T ChannelAdminLogEventActionParticipantJoinByInvite fe9fc158 invite,via_chatlist
T ChannelAdminLogEventActionExportedInviteDelete 5a50fca4 invite
T ChannelAdminLogEventActionExportedInviteRevoke 410a134e invite
T ChannelAdminLogEventActionExportedInviteEdit e90ebb59 prev_invite,new_invite
T ChannelAdminLogEventActionParticipantVolume 3e7f6847 participant
T ChannelAdminLogEventActionChangeHistoryTTL 6e941a38 prev_value,new_value
T ChannelAdminLogEventActionParticipantJoinByRequest afb6144a invite,approved_by
T ChannelAdminLogEventActionToggleNoForwards cb2ac766 new_value
T ChannelAdminLogEventActionSendMessage 278f2868 message
T ChannelAdminLogEventActionChangeAvailableReactions be4e0ef8 prev_value,new_value
T ChannelAdminLogEventActionChangeUsernames f04fb3a9 prev_value,new_value
T ChannelAdminLogEventActionToggleForum 2cc6383 new_value
T ChannelAdminLogEventActionCreateTopic 58707d28 topic
T ChannelAdminLogEventActionEditTopic f06fe208 prev_topic,new_topic
T ChannelAdminLogEventActionDeleteTopic ae168909 topic
T ChannelAdminLogEventActionPinTopic 5d8d353b prev_topic,new_topic
T ChannelAdminLogEventActionToggleAntiSpam 64f36dfc new_value
T ChannelAdminLogEventActionChangePeerColor 5796e780 prev_value,new_value
T ChannelAdminLogEventActionChangeProfilePeerColor 5e477b25 prev_value,new_value
T ChannelAdminLogEventActionChangeWallpaper 31bb5d52 prev_value,new_value
T ChannelAdminLogEventActionChangeEmojiStatus 3ea9feb1 prev_value,new_value
T ChannelAdminLogEventActionChangeEmojiStickerSet 46d840ab prev_stickerset,new_stickerset
T ChannelAdminLogEventActionToggleSignatureProfiles 60a79c79 new_value
T ChannelAdminLogEventActionParticipantSubExtend 64642db3 prev_participant,new_participant
T ChannelAdminLogEventActionToggleAutotranslation c517f77e new_value
T ChannelAdminLogEventActionParticipantEditRank 5806b4ec user_id,prev_rank,new_rank
T ChannelAdminLogEvent 1fad68cd id,date,user_id,action
N channels AdminLogResults ed8af74d events,chats,users
T ChannelAdminLogEventsFilter ea107ae4 join,leave,invite,ban,unban,kick,unkick,promote,demote,info,settings,pinned,edit,delete,group_call,invites,send,forums,sub_extend,edit_rank
T PopularContact 5ce14175 client_id,importers
N messages FavedStickersNotModified 9e8fa6d3 
N messages FavedStickers 2cb51097 hash,packs,stickers
T RecentMeUrlUnknown 46e1d13d url
T RecentMeUrlUser b92c09e2 url,user_id
T RecentMeUrlChat b2da71d2 url,chat_id
T RecentMeUrlChatInvite eb49081d url,chat_invite
T RecentMeUrlStickerSet bc0a57dc url,set
N help RecentMeUrls e0310d7 urls,chats,users
T InputSingleMedia 1cc6e91f media,random_id,message,entities
T WebAuthorization a6f8f452 hash,bot_id,domain,browser,platform,date_created,date_active,ip,region
N account WebAuthorizations ed56c9fc authorizations,users
T InputMessageID a676a322 id
T InputMessageReplyTo bad88395 id
T InputMessagePinned 86872538 
T InputMessageCallbackQuery acfa1a7e id,query_id
T InputDialogPeer fcaafeb7 peer
T InputDialogPeerFolder 64600527 folder_id
T InputDialogPeerCommunity 69ef72c4 community
T DialogPeer e56dbf05 peer
T DialogPeerFolder 514519e2 folder_id
T DialogPeerCommunity 2f65c8e4 community_id
N messages FoundStickerSetsNotModified d54b65d 
N messages FoundStickerSets 8af09dd2 hash,sets
T FileHash f39b035c offset,limit,hash
T InputClientProxy 75588b3f address,port
N help TermsOfServiceUpdateEmpty e3309f7f expires
N help TermsOfServiceUpdate 28ecf961 expires,terms_of_service
T InputSecureFileUploaded 3334b0f0 id,parts,md5_checksum,file_hash,secret
T InputSecureFile 5367e5be id,access_hash
T SecureFileEmpty 64199744 
T SecureFile 7d09c27e id,access_hash,size,dc_id,date,file_hash,secret
T SecureData 8aeabec3 data,data_hash,secret
T SecurePlainPhone 7d6099dd phone
T SecurePlainEmail 21ec5a5f email
T SecureValueTypePersonalDetails 9d2a81e3 
T SecureValueTypePassport 3dac6a00 
T SecureValueTypeDriverLicense 6e425c4 
T SecureValueTypeIdentityCard a0d0744b 
T SecureValueTypeInternalPassport 99a48f23 
T SecureValueTypeAddress cbe31e26 
T SecureValueTypeUtilityBill fc36954e 
T SecureValueTypeBankStatement 89137c0d 
T SecureValueTypeRentalAgreement 8b883488 
T SecureValueTypePassportRegistration 99e3806a 
T SecureValueTypeTemporaryRegistration ea02ec33 
T SecureValueTypePhone b320aadb 
T SecureValueTypeEmail 8e3ca7ee 
T SecureValue 187fa0ca type,hash,data,front_side,reverse_side,selfie,translation,files,plain_data
T InputSecureValue db21d0a7 type,data,front_side,reverse_side,selfie,translation,files,plain_data
T SecureValueHash ed1ecdb0 type,hash
T SecureValueErrorData e8a40bd9 type,data_hash,field,text
T SecureValueErrorFrontSide be3dfa type,file_hash,text
T SecureValueErrorReverseSide 868a2aa5 type,file_hash,text
T SecureValueErrorSelfie e537ced6 type,file_hash,text
T SecureValueErrorFile 7a700873 type,file_hash,text
T SecureValueErrorFiles 666220e9 type,file_hash,text
T SecureValueError 869d758f type,hash,text
T SecureValueErrorTranslationFile a1144770 type,file_hash,text
T SecureValueErrorTranslationFiles 34636dd8 type,file_hash,text
T SecureCredentialsEncrypted 33f0ea47 data,hash,secret
N account AuthorizationForm ad2e1cd8 required_types,values,errors,users,privacy_policy_url
N account SentEmailCode 811f854f email_pattern,length
N help DeepLinkInfoEmpty 66afa166 
N help DeepLinkInfo 6a4ee832 message,entities,update_app
T SavedPhoneContact 1142bd56 phone,first_name,last_name,date
N account Takeout 4dba4501 id
T PasswordKdfAlgoUnknown d45ab096 
T PasswordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow 3a912d4a salt1,salt2,g,p
T SecurePasswordKdfAlgoUnknown 4a8537 
T SecurePasswordKdfAlgoPBKDF2HMACSHA512iter100000 bbf2dda0 salt
T SecurePasswordKdfAlgoSHA512 86471d92 salt
T SecureSecretSettings 1527bcac secure_algo,secure_secret,secure_secret_id
T InputCheckPasswordEmpty 9880f658 
T InputCheckPasswordSRP d27ff082 srp_id,A,M1
T SecureRequiredType 829d99da type,native_names,selfie_required,translation_required
T SecureRequiredTypeOneOf 27477b4 types
N help PassportConfigNotModified bfb9f457 
N help PassportConfig a098d6af hash,countries_langs
T InputAppEvent 1d1b1245 time,type,peer,data
T JsonObjectValue c0de1bd9 key,value
T JsonNull 3f6d7b68 
T JsonBool c7345e6a value
T JsonNumber 2be0dfa4 value
T JsonString b71e767a value
T JsonArray f7444763 value
T JsonObject 99c1d49d value
T PageTableCell 34566b6a text,colspan,rowspan,header,align_center,align_right,valign_middle,valign_bottom
T PageTableRow e0c0c5e5 cells
T PageCaption 6f747657 text,credit
T PageListItemText 2f58683c text,checkbox,checked
T PageListItemBlocks 63ca67aa blocks,checkbox,checked
T PageListOrderedItemText 15031189 text,num,value,type,checkbox,checked
T PageListOrderedItemBlocks 8ff2d5f0 blocks,num,value,type,checkbox,checked
T PageRelatedArticle b390dc08 url,webpage_id,title,description,photo_id,author,published_date
T Page 98657f0d url,blocks,photos,documents,views,part,rtl,v2
N help SupportName 8c05f1c9 name
N help UserInfoEmpty f3ae2eed 
N help UserInfo 1eb3758 message,entities,author,date
T PollAnswer 4b7d786a text,option,media,added_by,date
T InputPollAnswer 199fed96 text,media
T Poll 966e2dbf id,question,answers,hash,close_period,close_date,countries_iso2,closed,public_voters,multiple_choice,quiz,open_answers,revoting_disabled,shuffle_answers,hide_results_until_close,creator,subscribers_only
T PollAnswerVoters 3645230a option,voters,recent_voters,chosen,correct
T PollResults ba7bb15e results,total_voters,recent_voters,solution,solution_entities,solution_media,min,has_unread_votes,can_view_stats
T ChatOnlines f041e250 onlines
T StatsURL 47a971e0 url
T ChatAdminRights 5fb224d5 change_info,post_messages,edit_messages,delete_messages,ban_users,invite_users,pin_messages,add_admins,anonymous,manage_call,other,manage_topics,post_stories,edit_stories,delete_stories,manage_direct_messages,manage_ranks,manage_linked_peers,manage_welcome_messages
T ChatBannedRights 9f120418 until_date,view_messages,send_messages,send_media,send_stickers,send_gifs,send_games,send_inline,embed_links,send_polls,change_info,invite_users,pin_messages,manage_topics,send_photos,send_videos,send_roundvideos,send_audios,send_voices,send_docs,send_plain,edit_rank,send_reactions,manage_linked_peers
T InputWallPaper e630b979 id,access_hash
T InputWallPaperSlug 72091c80 slug
T InputWallPaperNoFile 967a462e id
N account WallPapersNotModified 1c199183 
N account WallPapers cdc3858c hash,wallpapers
T CodeSettings ad253d78 logout_tokens,token,app_sandbox,allow_flashcall,current_number,allow_app_hash,allow_missed_call,allow_firebase,unknown_number
T WallPaperSettings 372efcd0 background_color,second_background_color,third_background_color,fourth_background_color,intensity,rotation,emoticon,blur,motion
T AutoDownloadSettings baa57628 photo_size_max,video_size_max,file_size_max,video_upload_maxbitrate,small_queue_active_operations_max,large_queue_active_operations_max,disabled,video_preload_large,audio_preload_next,phonecalls_less_data,stories_preload
N account AutoDownloadSettings 63cacf26 low,medium,high
T EmojiKeyword d5b3b9f9 keyword,emoticons
T EmojiKeywordDeleted 236df622 keyword,emoticons
T EmojiKeywordsDifference 5cc761bd lang_code,from_version,version,keywords
T EmojiURL a575739d url
T EmojiLanguage b3fb5361 lang_code
T Folder ff544e65 id,title,photo,autofill_new_broadcasts,autofill_public_groups,autofill_new_correspondents
T InputFolderPeer fbd2c296 peer,folder_id
T FolderPeer e9baa668 peer,folder_id
N messages SearchCounter e844ebff filter,count,inexact
T UrlAuthResultRequest bdca6167 bot,domain,browser,platform,ip,region,match_codes,user_id_hint,verified_app_name,tc_session_id,tc_client_id,request_write_access,request_phone_number,match_codes_first,is_app,request_wallet
T UrlAuthResultAccepted 623a8fa0 url
T UrlAuthResultDefault a9d6db1f 
T ChannelLocationEmpty bfb5ad8b 
T ChannelLocation 209b82db geo_point,address
T PeerLocated ca461b5d peer,expires,distance
T PeerSelfLocated f8ec284b expires
T RestrictionReason d072acb4 platform,reason,text
T InputTheme 3c5693e9 id,access_hash
T InputThemeSlug f5890df1 slug
T Theme a00e67d6 id,access_hash,slug,title,document,settings,emoticon,installs_count,creator,default,for_chat
N account ThemesNotModified f41eb622 
N account Themes 9a3d8c6d hash,themes
N auth LoginToken 629f1980 expires,token
N auth LoginTokenMigrateTo 68e9916 dc_id,token
N auth LoginTokenSuccess 390d5c5e authorization
N account ContentSettings 57e28221 sensitive_enabled,sensitive_can_change
N messages InactiveChats a927fec5 dates,chats,users
T BaseThemeClassic c3a12462 
T BaseThemeDay fbd81688 
T BaseThemeNight b7b31ea8 
T BaseThemeTinted 6d5f77ee 
T BaseThemeArctic 5b11125a 
T InputThemeSettings 8fde504f base_theme,accent_color,outbox_accent_color,message_colors,wallpaper,wallpaper_settings,message_colors_animated
T ThemeSettings fa58b6d4 base_theme,accent_color,outbox_accent_color,message_colors,wallpaper,message_colors_animated
T WebPageAttributeTheme 54b56617 documents,settings
T WebPageAttributeStory 2e94c3e7 peer,id,story
T WebPageAttributeStickerSet 50cc03d3 stickers,emojis,text_color
T WebPageAttributeUniqueStarGift cf6f6db8 gift
T WebPageAttributeStarGiftCollection 31cad303 icons
T WebPageAttributeStarGiftAuction 1c641c2 gift,end_date
T WebPageAttributeAiComposeTone 7781fe18 emoji_id
N messages VotesList 4899484e count,votes,chats,users,next_offset
T BankCardOpenUrl f568028a url,name
N payments BankCardData 3e24e573 title,open_urls
T DialogFilter aa472651 id,title,pinned_peers,include_peers,exclude_peers,emoticon,color,contacts,non_contacts,groups,broadcasts,bots,exclude_muted,exclude_read,exclude_archived,title_noanimate
T DialogFilterDefault 363293ae 
T DialogFilterChatlist 96537bd7 id,title,pinned_peers,include_peers,emoticon,color,has_my_invites,title_noanimate
T DialogFilterSuggested 77744d4a filter,description
T StatsDateRangeDays b637edaf min_date,max_date
T StatsAbsValueAndPrev cb43acde current,previous
T StatsPercentValue cbce2fe0 part,total
T StatsGraphAsync 4a27eb2d token
T StatsGraphError bedc9822 error
T StatsGraph 8ea464b6 json,zoom_token
N stats BroadcastStats 396ca5fc period,followers,views_per_post,shares_per_post,reactions_per_post,views_per_story,shares_per_story,reactions_per_story,enabled_notifications,growth_graph,followers_graph,mute_graph,top_hours_graph,interactions_graph,iv_interactions_graph,views_by_source_graph,new_followers_by_source_graph,languages_graph,reactions_by_emotion_graph,story_interactions_graph,story_reactions_by_emotion_graph,recent_posts_interactions
N help PromoDataEmpty 98f6ac75 expires
N help PromoData 8a4d87a expires,pending_suggestions,dismissed_suggestions,chats,users,peer,psa_type,psa_message,custom_pending_suggestion,proxy
T VideoSize de33b094 type,w,h,size,video_start_ts
T VideoSizeEmojiMarkup f85c413c emoji_id,background_colors
T VideoSizeStickerMarkup da082fe stickerset,sticker_id,background_colors
T StatsGroupTopPoster 9d04af9b user_id,messages,avg_chars
T StatsGroupTopAdmin d7584c87 user_id,deleted,kicked,banned
T StatsGroupTopInviter 535f779d user_id,invitations
N stats MegagroupStats ef7ff916 period,members,messages,viewers,posters,growth_graph,members_graph,new_members_by_source_graph,languages_graph,messages_graph,actions_graph,top_hours_graph,weekdays_graph,top_posters,top_admins,top_inviters,users
T GlobalPrivacySettings fe41b34f noncontact_peers_paid_stars,disallowed_gifts,archive_and_mute_new_noncontact_peers,keep_archived_unmuted,keep_archived_folders,hide_read_marks,new_noncontact_peers_require_premium,display_gifts_button
N help CountryCode 4203c5ef country_code,prefixes,patterns
N help Country c3878e23 iso2,default_name,country_codes,name,hidden
N help CountriesListNotModified 93cc1f32 
N help CountriesList 87d0759e countries,hash
T MessageViews 455b853d views,forwards,replies
N messages MessageViews b6c4f543 views,chats,users
N messages DiscussionMessage a6341782 messages,unread_count,chats,users,max_id,read_inbox_max_id,read_outbox_max_id
T MessageReplyHeader ddb5ab75 reply_to_msg_id,reply_to_peer_id,reply_from,reply_media,reply_to_top_id,quote_text,quote_entities,quote_offset,todo_item_id,poll_option,quote_rich,reply_to_scheduled,forum_topic,quote,reply_to_ephemeral
T MessageReplyStoryHeader e5af939 peer,story_id
T MessageReplies 83d60fc2 replies,replies_pts,recent_repliers,channel_id,max_id,read_max_id,comments
T PeerBlocked e8fd8014 peer_id,date
N stats MessageStats 7fe91c14 views_graph,reactions_by_emotion_graph
T GroupCallDiscarded 7780bcb4 id,access_hash,duration
T GroupCall efb2b617 id,access_hash,participants_count,unmuted_video_limit,version,title,stream_dc_id,record_start_date,schedule_date,unmuted_video_count,invite_link,send_paid_messages_stars,default_send_as,join_muted,can_change_join_muted,join_date_asc,schedule_start_subscribed,can_start_video,record_video_active,rtmp_stream,listeners_hidden,conference,creator,messages_enabled,can_change_messages_enabled,min
T InputGroupCall d8aa840f id,access_hash
T InputGroupCallSlug fe06823f slug
T InputGroupCallInviteMessage 8c10603f msg_id
T GroupCallParticipant 2a3dc7ac peer,date,source,active_date,volume,about,raise_hand_rating,video,presentation,paid_stars_total,muted,left,can_self_unmute,just_joined,versioned,min,muted_by_you,volume_by_admin,self,video_joined
N phone GroupCall 9e727aad call,participants,participants_next_offset,chats,users
N phone GroupParticipants f47751b6 count,participants,next_offset,chats,users,version
T InlineQueryPeerTypeSameBotPM 3081ed9d 
T InlineQueryPeerTypePM 833c0fac 
T InlineQueryPeerTypeChat d766c50a 
T InlineQueryPeerTypeMegagroup 5ec4be43 
T InlineQueryPeerTypeBroadcast 6334ee9a 
T InlineQueryPeerTypeBotPM e3b2d0c 
N messages HistoryImport 1662af0b id
N messages HistoryImportParsed 5e0fb7b9 title,pm,group
N messages AffectedFoundMessages ef8d3e6c pts,pts_count,offset,messages
T ChatInviteImporter 8c5adfd9 user_id,date,about,approved_by,requested,via_chatlist
N messages ExportedChatInvites bdc62dcc count,invites,users
N messages ExportedChatInvite 1871be50 invite,users
N messages ExportedChatInviteReplaced 222600ef invite,new_invite,users
N messages ChatInviteImporters 81b6b00a count,importers,users
T ChatAdminWithInvites f2ecef23 admin_id,invites_count,revoked_invites_count
N messages ChatAdminsWithInvites b69b72d7 admins,users
N messages CheckedHistoryImportPeer a24de717 confirm_text
N phone JoinAsPeers afe5623f peers,chats,users
N phone ExportedGroupCallInvite 204bd158 link
T GroupCallParticipantVideoSourceGroup dcb118b7 semantics,sources
T GroupCallParticipantVideo 67753ac8 endpoint,source_groups,audio_source,paused
N stickers SuggestedShortName 85fea03f short_name
T BotCommandScopeDefault 2f6cb2ab 
T BotCommandScopeUsers 3c4f04d8 
T BotCommandScopeChats 6fe1a881 
T BotCommandScopeChatAdmins b9aa606a 
T BotCommandScopePeer db9d897d peer
T BotCommandScopePeerAdmins 3fd863d1 peer
T BotCommandScopePeerUser a1321f3 peer,user_id
N account ResetPasswordFailedWait e3779861 retry_date
N account ResetPasswordRequestedWait e9effc7d until_date
N account ResetPasswordOk e926d63e 
T ChatTheme c3dffc04 emoticon
T ChatThemeUniqueGift 3458f9c8 gift,theme_settings
N account ChatThemesNotModified e011e1c4 
N account ChatThemes be098173 hash,themes,chats,users,next_offset
T SponsoredMessage 7dbf8673 random_id,url,title,message,button_text,entities,photo,media,color,sponsor_info,additional_info,min_display_duration,max_display_duration,recommended,can_report
N messages SponsoredMessages ffda656d messages,chats,users,posts_between,start_delay,between_delay
N messages SponsoredMessagesEmpty 1839490f 
T SearchResultsCalendarPeriod c9b0539f date,min_msg_id,max_msg_id,count
N messages SearchResultsCalendar 147ee23c count,min_date,min_msg_id,periods,messages,chats,users,offset_id_offset,inexact
T SearchResultPosition 7f648b67 msg_id,date,offset
N messages SearchResultsPositions 53b22baf count,positions
N channels SendAsPeers f496b0c6 peers,chats,users
N users UserFull 3b6d152e full_user,chats,users
N messages PeerSettings 6880b94d settings,chats,users
N auth LoggedOut c3a2835f future_auth_token
T ReactionCount a3d1cb80 reaction,count,chosen_order
T MessageReactions a339f0b results,recent_reactions,top_reactors,min,can_see_list,reactions_as_tags
N messages MessageReactionsList 31bd492d count,reactions,chats,users,next_offset
T AvailableReaction c077ec01 reaction,title,static_icon,appear_animation,select_animation,activate_animation,effect_animation,around_animation,center_icon,inactive,premium
N messages AvailableReactionsNotModified 9f071957 
N messages AvailableReactions 768e3aad hash,reactions
T MessagePeerReaction 8c79b63c peer_id,date,reaction,big,unread,my
T GroupCallStreamChannel 80eb48af channel,scale,last_timestamp_ms
N phone GroupCallStreamChannels d0e482b2 channels
N phone GroupCallStreamRtmpUrl 2dbf3432 url,key
T AttachMenuBotIconColor 4576f3f0 name,color
T AttachMenuBotIcon b2a7386b name,icon,colors
T AttachMenuBot d90d8dfe bot_id,short_name,icons,peer_types,inactive,has_settings,request_write_access,show_in_attach_menu,show_in_side_menu,side_menu_disclaimer_needed
T AttachMenuBotsNotModified f1d88a5c 
T AttachMenuBots 3c4301c0 hash,bots,users
T AttachMenuBotsBot 93bf667f bot,users
T WebViewResultUrl 4d22ff98 url,query_id,fullsize,fullscreen,same_origin
T WebViewMessageSent c94511c msg_id
T BotMenuButtonDefault 7533a588 
T BotMenuButtonCommands 4258c205 
T BotMenuButton c7b57ce6 text,url
N account SavedRingtonesNotModified fbf6e8b1 
N account SavedRingtones c1e92cc5 hash,ringtones
T NotificationSoundDefault 97e8bebe 
T NotificationSoundNone 6f0c34df 
T NotificationSoundLocal 830b9ae4 title,data
T NotificationSoundRingtone ff6c8049 id
N account SavedRingtone b7263f6d 
N account SavedRingtoneConverted 1f307eb7 document
T AttachMenuPeerTypeSameBotPM 7d6be90e 
T AttachMenuPeerTypeBotPM c32bfa1a 
T AttachMenuPeerTypePM f146d31f 
T AttachMenuPeerTypeChat 509113f 
T AttachMenuPeerTypeBroadcast 7bfbdefc 
T InputInvoiceMessage c5b56859 peer,msg_id
T InputInvoiceSlug c326caef slug
T InputInvoicePremiumGiftCode 98986c0d purpose,option
T InputInvoiceStars 65f00ce3 purpose
T InputInvoiceChatInviteSubscription 34e793f1 hash
T InputInvoiceStarGift e8625e92 peer,gift_id,message,hide_name,include_upgrade
T InputInvoiceStarGiftUpgrade 4d818d5d stargift,keep_original_details
T InputInvoiceStarGiftTransfer 4a5f5bd9 stargift,to_id
T InputInvoicePremiumGiftStars dabab2ef user_id,months,message
T InputInvoiceBusinessBotTransferStars f4997e42 bot,stars
T InputInvoiceStarGiftResale e9b0c658 slug,to_id,message,ton,show_name
T InputInvoiceStarGiftPrepaidUpgrade 9a0b48b8 peer,hash
T InputInvoicePremiumAuthCode 3e77f614 purpose
T InputInvoiceStarGiftDropOriginalDetails 923d8d1 stargift
T InputInvoiceStarGiftAuctionBid 1ecafa10 gift_id,bid_amount,peer,message,hide_name,update_bid
N payments ExportedInvoice aed0cbd9 url
N messages TranscribedAudio cfb9d957 transcription_id,text,trial_remains_num,trial_remains_until_date,pending
N help PremiumPromo 5334759c status_text,status_entities,video_sections,videos,period_options,users
T InputStorePaymentPremiumSubscription a6751e66 restore,upgrade
T InputStorePaymentGiftPremium 616f7fe8 user_id,currency,amount
T InputStorePaymentPremiumGiftCode fb790393 users,currency,amount,boost_peer,message
T InputStorePaymentPremiumGiveaway 160544ca boost_peer,random_id,until_date,currency,amount,additional_peers,countries_iso2,prize_description,only_new_subscribers,winners_are_visible
T InputStorePaymentStarsTopup f9a2a6cb stars,currency,amount,spend_purpose_peer
T InputStorePaymentStarsGift 1d741ef7 user_id,stars,currency,amount
T InputStorePaymentStarsGiveaway 751f08fa stars,boost_peer,random_id,until_date,currency,amount,users,additional_peers,countries_iso2,prize_description,only_new_subscribers,winners_are_visible
T InputStorePaymentAuthCode 3fc18057 phone_number,phone_code_hash,premium_days,currency,amount,restore
T PaymentFormMethod 88f8f21b url,title
T EmojiStatusEmpty 2de11aae 
T EmojiStatus e7ff068a document_id,until
T EmojiStatusCollectible 7184603b collectible_id,document_id,title,slug,pattern_document_id,center_color,edge_color,pattern_color,text_color,until
T InputEmojiStatusCollectible 7141dbf collectible_id,until
N account EmojiStatusesNotModified d08ce645 
N account EmojiStatuses 90c467d1 hash,statuses
T ReactionEmpty 79f5d419 
T ReactionEmoji 1b2286b8 emoticon
T ReactionCustomEmoji 8935fc73 document_id
T ReactionPaid 523da4eb 
T ChatReactionsNone eafc32bc 
T ChatReactionsAll 52928bca allow_custom
T ChatReactionsSome 661d4037 reactions
N messages ReactionsNotModified b06fdbdf 
N messages Reactions eafdf716 hash,reactions
T EmailVerifyPurposeLoginSetup 4345be73 phone_number,phone_code_hash
T EmailVerifyPurposeLoginChange 527d22eb 
T EmailVerifyPurposePassport bbf51685 
T EmailVerificationCode 922e55a9 code
T EmailVerificationGoogle db909ec2 token
T EmailVerificationApple 96d074fd token
N account EmailVerified 2b96cd1b email
N account EmailVerifiedLogin e1bb0d61 email,sent_code
T PremiumSubscriptionOption 5f2d1df2 months,currency,amount,bot_url,transaction,store_product,current,can_purchase_upgrade
T SendAsPeer b81c7034 peer,premium_required
T MessageExtendedMediaPreview ad628cc8 w,h,thumb,video_duration
T MessageExtendedMedia ee479c64 media
T StickerKeyword fcfeb29c document_id,keyword
T Username b4073647 username,editable,active,deletable,expired
T ForumTopicDeleted 23f109b id
T ForumTopic fcdad815 id,date,peer,title,icon_color,top_message,read_inbox_max_id,read_outbox_max_id,unread_count,unread_mentions_count,unread_reactions_count,unread_poll_votes_count,from_id,notify_settings,icon_emoji_id,draft,my,closed,pinned,short,hidden,title_missing
N messages ForumTopics 367617d3 count,topics,messages,chats,users,pts,order_by_create_date
T DefaultHistoryTTL 43b46b20 period
T ExportedContactToken 41bf109b url,expires
T RequestPeerTypeUser 5f3b8a00 bot,premium
T RequestPeerTypeChat c9f06e1b has_username,forum,user_admin_rights,bot_admin_rights,creator,bot_participant
T RequestPeerTypeBroadcast 339bef6c has_username,user_admin_rights,bot_admin_rights,creator
T RequestPeerTypeCreateBot 3e81e078 suggested_name,suggested_username,bot_managed
T EmojiListNotModified 481eadfa 
T EmojiList 7a1e11d1 hash,document_id
T EmojiGroup 7a9abda9 title,icon_emoji_id,emoticons
T EmojiGroupGreeting 80d26cc7 title,icon_emoji_id,emoticons
T EmojiGroupPremium 93bcf34 title,icon_emoji_id
N messages EmojiGroupsNotModified 6fb4ad87 
N messages EmojiGroups 881fb94b hash,groups
T TextWithEntities 751f3146 text,entities
N messages TranslateResult 33db32f8 result
T AutoSaveSettings c84834ce video_max_size,photos,videos
T AutoSaveException 81602d47 peer,settings
N account AutoSaveSettings 4c3e069d users_settings,chats_settings,broadcasts_settings,exceptions,chats,users
N help AppConfigNotModified 7cde641d 
N help AppConfig dd18782e hash,config
T InputBotAppID a920bd7a id,access_hash
T InputBotAppShortName 908c0407 bot_id,short_name
T BotAppNotModified 5da674b7 
T BotApp 95fcd1d6 id,access_hash,short_name,title,description,photo,hash,document
N messages BotApp eb50adf5 app,inactive,request_write_access,has_settings
T InlineBotWebView b57295d5 text,url
T ReadParticipantDate 4a4ff172 user_id,date
T InputChatlistDialogFilter f3e0da33 filter_id
T ExportedChatlistInvite c5181ac title,url,peers
N chatlists ExportedChatlistInvite 10e6e3a6 filter,invite
N chatlists ExportedInvites 10ab6dc7 invites,chats,users
N chatlists ChatlistInviteAlready fa87f659 filter_id,missing_peers,already_peers,chats,users
N chatlists ChatlistInvite f10ece2f title,peers,chats,users,emoticon,title_noanimate
N chatlists ChatlistUpdates 93bd878d missing_peers,chats,users
N bots BotInfo e8a775b0 name,about,description
T MessagePeerVote b6cc2d5c peer,option,date
T MessagePeerVoteInputOption 74cda504 peer,date
T MessagePeerVoteMultiple 4628f6e6 peer,options,date
T StoryViews 8d595cd6 views_count,forwards_count,reactions,reactions_count,recent_viewers,has_viewers
T StoryItemDeleted 51e6ee4f id
T StoryItemSkipped ffadc913 id,date,expire_date,close_friends,live
T StoryItem 16a4b93c id,date,expire_date,media,from_id,fwd_from,caption,entities,media_areas,privacy,views,sent_reaction,albums,music,pinned,public,close_friends,min,noforwards,edited,contacts,selected_contacts,out
N stories AllStoriesNotModified 1158fe3e state,stealth_mode
N stories AllStories 6efc5e81 count,state,peer_stories,chats,users,stealth_mode,has_more
N stories Stories 63c3dd0a count,stories,chats,users,pinned_to_top
T StoryView b0bdeac5 user_id,date,reaction,blocked,blocked_my_stories_from
T StoryViewPublicForward 9083670b message,blocked,blocked_my_stories_from
T StoryViewPublicRepost bd74cf49 peer_id,story,blocked,blocked_my_stories_from
N stories StoryViewsList 59d78fc5 count,views_count,forwards_count,reactions_count,views,chats,users,next_offset
N stories StoryViews de9eed1d views,users
T InputReplyToMessage 75c1ad70 reply_to_msg_id,top_msg_id,reply_to_peer_id,quote_text,quote_entities,quote_offset,monoforum_peer_id,todo_item_id,poll_option,quote_rich
T InputReplyToStory 5881323a peer,story_id
T InputReplyToMonoForum 69d66c45 monoforum_peer_id
T InputReplyToEphemeralMessage 4119b95e id
T ExportedStoryLink 3fc9053b link
T StoriesStealthMode 712e27fd active_until_date,cooldown_until_date
T MediaAreaCoordinates cfc9e002 x,y,w,h,rotation,radius
T MediaAreaVenue be82db9c coordinates,geo,title,address,provider,venue_id,venue_type
T InputMediaAreaVenue b282217f coordinates,query_id,result_id
T MediaAreaGeoPoint cad5452d coordinates,geo,address
T MediaAreaSuggestedReaction 14455871 coordinates,reaction,dark,flipped
T MediaAreaChannelPost 770416af coordinates,channel_id,msg_id
T InputMediaAreaChannelPost 2271f2bf coordinates,channel,msg_id
T MediaAreaUrl 37381085 coordinates,url
T MediaAreaWeather 49a6549c coordinates,emoji,temperature_c,color
T MediaAreaStarGift 5787686d coordinates,slug
T PeerStories 9a35e999 peer,stories,max_read_id
N stories PeerStories cae68768 stories,chats,users
N messages WebPage fd5e12bd webpage,chats,users
T PremiumGiftCodeOption 257e962b users,months,currency,amount,store_product,store_quantity
N payments CheckedGiftCode eb983f8f date,days,chats,users,from_id,giveaway_msg_id,to_id,used_date,via_giveaway
N payments GiveawayInfo 4367daa0 start_date,joined_too_early_date,admin_disallowed_chat_id,disallowed_country,participating,preparing_results
N payments GiveawayInfoResults e175e66f start_date,finish_date,winners_count,gift_code_slug,stars_prize,activated_count,winner,refunded
T PrepaidGiveaway b2539d54 id,months,quantity,date
T PrepaidStarsGiveaway 9a9d77e0 id,stars,quantity,boosts,date
T Boost 4b3e14d6 id,date,expires,user_id,giveaway_msg_id,used_gift_slug,multiplier,stars,gift,giveaway,unclaimed
N premium BoostsList 86f8613c count,boosts,users,next_offset
T MyBoost c448415c slot,date,expires,peer,cooldown_until_date
N premium MyBoosts 9ae228e2 my_boosts,chats,users
N premium BoostsStatus 4959427a level,current_level_boosts,boosts,boost_url,gift_boosts,next_level_boosts,premium_audience,prepaid_giveaways,my_boost_slots,my_boost
T StoryFwdHeader b826e150 from,from_name,story_id,modified
T PostInteractionCountersMessage e7058e7f msg_id,views,forwards,reactions
T PostInteractionCountersStory 8a480e27 story_id,views,forwards,reactions
N stats StoryStats 50cd067c views_graph,reactions_by_emotion_graph
T PublicForwardMessage 1f2bf4a message
T PublicForwardStory edf3add0 peer,story
N stats PublicForwards 93037e20 count,forwards,chats,users,next_offset
T PeerColor b54b5acf color,background_emoji_id
T PeerColorCollectible b9c0639a collectible_id,gift_emoji_id,background_emoji_id,accent_color,colors,dark_accent_color,dark_colors
T InputPeerColorCollectible b8ea86a9 collectible_id
N help PeerColorSet 26219a58 colors
N help PeerColorProfileSet 767d61eb palette_colors,bg_colors,story_colors
N help PeerColorOption adec6ebe color_id,colors,dark_colors,channel_min_level,group_min_level,hidden
N help PeerColorsNotModified 2ba1f5ce 
N help PeerColors f8ed08 hash,colors
T StoryReaction 6090d6d5 peer_id,date,reaction
T StoryReactionPublicForward bbab2643 message
T StoryReactionPublicRepost cfcd0f13 peer_id,story
N stories StoryReactionsList aa5f789c count,reactions,chats,users,next_offset
T SavedDialog bd87cb6c peer,top_message,pinned
T MonoForumDialog 64407ea7 peer,top_message,read_inbox_max_id,read_outbox_max_id,unread_count,unread_reactions_count,draft,unread_mark,nopaid_messages_exception
N messages SavedDialogs f83ae221 dialogs,messages,chats,users
N messages SavedDialogsSlice 44ba9dd9 count,dialogs,messages,chats,users
N messages SavedDialogsNotModified c01f6fe8 count
T SavedReactionTag cb6ff828 reaction,count,title
N messages SavedReactionTagsNotModified 889b59ef 
N messages SavedReactionTags 3259950a tags,hash
T OutboxReadDate 3bb842ac date
N smsjobs EligibleToJoin dc8b44cf terms_url,monthly_sent_sms
N smsjobs Status 2aee9191 recent_sent,recent_since,recent_remains,total_sent,total_since,terms_url,last_gift_slug,allow_international
T SmsJob e6a1eeb8 job_id,phone_number,text
T BusinessWeeklyOpen 120b1ab9 start_minute,end_minute
T BusinessWorkHours 8c92b098 timezone_id,weekly_open,open_now
T BusinessLocation ac5c1af7 address,geo_point
T InputBusinessRecipients 6f8b32aa users,existing_chats,new_chats,contacts,non_contacts,exclude_selected
T BusinessRecipients 21108ff7 users,existing_chats,new_chats,contacts,non_contacts,exclude_selected
T BusinessAwayMessageScheduleAlways c9b9e2b9 
T BusinessAwayMessageScheduleOutsideWorkHours c3f2f501 
T BusinessAwayMessageScheduleCustom cc4d9ecc start_date,end_date
T InputBusinessGreetingMessage 194cb3b shortcut_id,recipients,no_activity_days
T BusinessGreetingMessage e519abab shortcut_id,recipients,no_activity_days
T InputBusinessAwayMessage 832175e0 shortcut_id,schedule,recipients,offline_only
T BusinessAwayMessage ef156a5c shortcut_id,schedule,recipients,offline_only
T Timezone ff9289f5 id,name,utc_offset
N help TimezonesListNotModified 970708cc 
N help TimezonesList 7b74ed71 timezones,hash
T QuickReply 697102b shortcut_id,shortcut,top_message,count
T InputQuickReplyShortcut 24596d41 shortcut
T InputQuickReplyShortcutId 1190cf1 shortcut_id
N messages QuickReplies c68d6695 quick_replies,messages,chats,users
N messages QuickRepliesNotModified 5f91eb5b 
T ConnectedBot 33ed001 bot_id,recipients,rights,device,date,location
N account ConnectedBots 17d7f87b connected_bots,users
N messages DialogFilters 2ad93719 filters,tags_enabled
T Birthday 6c8e1e06 day,month,year
T BotBusinessConnection 8f34b2f5 connection_id,user_id,dc_id,date,rights,disabled
T InputBusinessIntro 9c469cd title,description,sticker
T BusinessIntro 5a0a066d title,description,sticker
N messages MyStickers faff629d count,sets
T InputCollectibleUsername e39460a9 username
T InputCollectiblePhone a2e214a4 phone
N fragment CollectibleInfo 6ebdff91 purchase_date,currency,amount,crypto_currency,crypto_amount,url
T InputBusinessBotRecipients c4e5921e users,exclude_users,existing_chats,new_chats,contacts,non_contacts,exclude_selected
T BusinessBotRecipients b88cf373 users,exclude_users,existing_chats,new_chats,contacts,non_contacts,exclude_selected
T ContactBirthday 1d998733 contact_id,birthday
N contacts ContactBirthdays 114ff30d contacts,users
T MissingInvitee 628c9224 user_id,premium_would_allow_invite,premium_required_for_pm
N messages InvitedUsers 7f5defa6 updates,missing_invitees
T InputBusinessChatLink 11679fa7 message,entities,title
T BusinessChatLink b4ae666f link,message,views,entities,title
N account BusinessChatLinks ec43a2d1 links,chats,users
N account ResolvedBusinessChatLinks 9a23af21 peer,message,chats,users,entities
T RequestedPeerUser d62ff46a user_id,first_name,last_name,username,photo
T RequestedPeerChat 7307544f chat_id,title,photo
T RequestedPeerChannel 8ba403e4 channel_id,title,username,photo
T SponsoredMessageReportOption 430d3150 text,option
N channels SponsoredMessageReportResultChooseOption 846f9e42 title,options
N channels SponsoredMessageReportResultAdsHidden 3e3bcf2f 
N channels SponsoredMessageReportResultReported ad798849 
T ReactionNotificationsFromContacts bac3a61a 
T ReactionNotificationsFromAll 4b9e22a0 
T ReactionsNotifySettings 71e4ea58 sound,show_previews,messages_notify_from,stories_notify_from,poll_votes_notify_from
T AvailableEffect 93c3e27e id,emoticon,effect_sticker_id,static_icon_id,effect_animation_id,premium_required
N messages AvailableEffectsNotModified d1ed9a5b 
N messages AvailableEffects bddb616e hash,effects,documents
T FactCheck b89bfccf hash,country,text,need_check
T StarsTransactionPeerUnsupported 95f2bfe4 
T StarsTransactionPeerAppStore b457b375 
T StarsTransactionPeerPlayMarket 7b560a0b 
T StarsTransactionPeerPremiumBot 250dbaf8 
T StarsTransactionPeerFragment e92fd902 
T StarsTransactionPeer d80da15d peer
T StarsTransactionPeerAds 60682812 
T StarsTransactionPeerAPI f9677aad 
T StarsTopupOption bd915c0 stars,currency,amount,store_product,extended
T StarsTransaction 13659eb0 id,amount,date,peer,title,description,photo,transaction_date,transaction_url,bot_payload,msg_id,extended_media,subscription_period,giveaway_post_id,stargift,floodskip_number,starref_commission_permille,starref_peer,starref_amount,paid_messages,premium_gift_months,ads_proceeds_from_date,ads_proceeds_to_date,refund,pending,failed,gift,reaction,stargift_upgrade,business_transfer,stargift_resale,posts_search,stargift_prepaid_upgrade,stargift_drop_original_details,phonegroup_message,stargift_auction_bid,offer
N payments StarsStatus 6c9ce8ed balance,chats,users,subscriptions,subscriptions_next_offset,subscriptions_missing_balance,history,next_offset
T FoundStory e87acbc0 peer,story
N stories FoundStories e2de7737 count,stories,chats,users,next_offset
T GeoPointAddress de4c5d93 country_iso2,state,city,street
T StarsRevenueStatus febe5491 current_balance,available_balance,overall_revenue,next_withdrawal_at,withdrawal_enabled
N payments StarsRevenueStats 6c207376 revenue_graph,status,usd_rate,top_hours_graph
N payments StarsRevenueWithdrawalUrl 1dab80b7 url
N payments StarsRevenueAdsAccountUrl 394e7f21 url
T InputStarsTransaction 206ae6d1 id,refund
T StarsGiftOption 5e0589f1 stars,currency,amount,store_product,extended
N bots PopularAppBots 1991b13b users,next_offset
T BotPreviewMedia 23e91ba3 date,media
N bots PreviewInfo ca71d64 media,lang_codes
T StarsSubscriptionPricing 5416d58 period,amount
T StarsSubscription 2e6eab1a id,peer,until_date,pricing,chat_invite_hash,title,photo,invoice_slug,canceled,can_refulfill,missing_balance,bot_canceled
T MessageReactor 4ba3a95a count,peer_id,top,my,anonymous
T StarsGiveawayOption 94ce852a stars,yearly_boosts,currency,amount,winners,store_product,extended,default
T StarsGiveawayWinnersOption 54236209 users,per_user_stars,default
T StarGift 313a9547 id,sticker,stars,convert_stars,availability_remains,availability_total,availability_resale,first_sale_date,last_sale_date,upgrade_stars,resell_min_stars,title,released_by,per_user_total,per_user_remains,locked_until_date,auction_slug,gifts_per_round,auction_start_date,upgrade_variants,background,limited,sold_out,birthday,require_premium,limited_per_user,peer_color_available,auction
T StarGiftUnique 85f0a9cd id,gift_id,title,slug,num,attributes,availability_issued,availability_total,owner_id,owner_name,owner_address,gift_address,resell_amount,released_by,value_amount,value_currency,value_usd_amount,theme_peer,peer_color,host_id,offer_min_stars,craft_chance_permille,require_premium,resale_ton_only,theme_available,burned,crafted
N payments StarGiftsNotModified a388a368 
N payments StarGifts 2ed82995 hash,gifts,chats,users
T MessageReportOption 7903e3d9 text,option
T ReportResultChooseOption f0e4e0b6 title,options
T ReportResultAddComment 6f09ac31 option,optional
T ReportResultReported 8db33c4b 
N messages BotPreparedInlineMessage 8ecf0511 id,expire_date
N messages PreparedInlineMessage ff57708d query_id,result,peer_types,cache_time,users
T BotAppSettings c99b1950 placeholder_path,background_color,background_dark_color,header_color,header_dark_color
T StarRefProgram dd0c66f2 bot_id,commission_permille,duration_months,end_date,daily_revenue_per_user
T ConnectedBotStarRef 19a13f71 url,date,bot_id,commission_permille,participants,revenue,duration_months,revoked
N payments ConnectedStarRefBots 98d5ea1d count,connected_bots,users
N payments SuggestedStarRefBots b4d5d859 count,suggested_bots,users,next_offset
T StarsAmount bbb6b4a3 amount,nanos
T StarsTonAmount 74aee3e0 amount
N messages FoundStickersNotModified 6010c534 next_offset
N messages FoundStickers 82c9e290 hash,stickers,next_offset
T BotVerifierSettings a12aefff icon,company,custom_description,can_modify_custom_description
T BotVerification f72e0ed9 bot_id,icon,description
T StarGiftAttributeModel 565251e2 name,document,rarity,crafted
T StarGiftAttributePattern 4e7085ea name,document,rarity
T StarGiftAttributeBackdrop 9f2504e4 name,backdrop_id,center_color,edge_color,pattern_color,text_color,rarity
T StarGiftAttributeOriginalDetails e0bff26c recipient_id,date,sender_id,message
N payments StarGiftUpgradePreview 3de1dfed sample_attributes,prices,next_prices
N users Users 62d706b8 users
N users UsersSlice 315a4974 count,users
N payments UniqueStarGift 416c56e8 gift,chats,users
N messages WebPagePreview 8c9a88ac media,chats,users
T SavedStarGift 41df43fc date,gift,from_id,message,msg_id,saved_id,convert_stars,upgrade_stars,can_export_at,transfer_stars,can_transfer_at,can_resell_at,collection_id,prepaid_upgrade_hash,drop_original_details_stars,gift_num,can_craft_at,name_hidden,unsaved,refunded,can_upgrade,pinned_to_top,upgrade_separate
N payments SavedStarGifts 95f389b1 count,gifts,chats,users,chat_notifications_enabled,next_offset
T InputSavedStarGiftUser 69279795 msg_id
T InputSavedStarGiftChat f101aa7f peer,saved_id
T InputSavedStarGiftSlug 2085c238 slug
N payments StarGiftWithdrawalUrl 84aa3a9c url
T PaidReactionPrivacyDefault 206ad49e 
T PaidReactionPrivacyAnonymous 1f0c1ad9 
T PaidReactionPrivacyPeer dc6cfcf0 peer
N account PaidMessagesRevenue 1e109708 stars_amount
T RequirementToContactEmpty 50a9839 
T RequirementToContactPremium e581e4e9 
T RequirementToContactPaidMessages b4f67e93 stars_amount
T BusinessBotRights a0624cf7 reply,read_messages,delete_sent_messages,delete_received_messages,edit_name,edit_bio,edit_profile_photo,edit_username,view_gifts,sell_gifts,change_gift_settings,transfer_and_upgrade_gifts,transfer_stars,manage_stories
T DisallowedGiftsSettings 71f276c4 disallow_unlimited_stargifts,disallow_limited_stargifts,disallow_unique_stargifts,disallow_premium_gifts,disallow_stargifts_from_channels
T SponsoredPeer c69708d3 random_id,peer,sponsor_info,additional_info
N contacts SponsoredPeersEmpty ea32b4b1 
N contacts SponsoredPeers eb032884 peers,chats,users
T StarGiftAttributeIdModel 48aaae3c document_id
T StarGiftAttributeIdPattern 4a162433 document_id
T StarGiftAttributeIdBackdrop 1f01c757 backdrop_id
T StarGiftAttributeCounter 2eb1b658 attribute,count
N payments ResaleStarGifts 947a12df count,gifts,chats,users,next_offset,attributes,attributes_hash,counters
N stories CanSendStoryCount c387c04e count_remains
T PendingSuggestion e7e82e12 suggestion,title,description,url
T TodoItem cba9a52f id,title
T TodoList 49b92a26 title,list,others_can_append,others_can_complete
T TodoCompletion 221bb5e4 id,completed_by,date
T SuggestedPost e8e37e5 price,schedule_date,accepted,rejected
T StarsRating 1b0e4f07 level,current_level_stars,stars,next_level_stars
T StarGiftCollection 9d6b13b0 collection_id,title,gifts_count,hash,icon
N payments StarGiftCollectionsNotModified a0ba4f17 
N payments StarGiftCollections 8a2932f3 collections
T StoryAlbum 9325705a album_id,title,icon_photo,icon_video
N stories AlbumsNotModified 564edaeb 
N stories Albums c3987a3a hash,albums
T SearchPostsFlood 3e0b5b6a total_daily,remains,stars_amount,wait_till,query_is_free
N payments UniqueStarGiftValueInfo 512fe446 currency,value,initial_sale_date,initial_sale_stars,initial_sale_price,last_sale_date,last_sale_price,floor_price,average_price,listed_count,fragment_listed_count,fragment_listed_url,last_sale_on_fragment,value_is_average
T ProfileTabPosts b98cd696 
T ProfileTabGifts 4d4bd46a 
T ProfileTabMedia 72c64955 
T ProfileTabFiles ab339c00 
T ProfileTabMusic 9f27d26e 
T ProfileTabVoice e477092e 
T ProfileTabLinks d3656499 
T ProfileTabGifs a2c0f695 
N users SavedMusicNotModified e3878aa4 count
N users SavedMusic 34a2f297 count,documents
N account SavedMusicIdsNotModified 4fc81d6e 
N account SavedMusicIds 998d6636 ids
N payments CheckCanSendGiftResultOk 374fa7ad 
N payments CheckCanSendGiftResultFail d5e58274 reason
T InputChatThemeEmpty 83268483 
T InputChatTheme c93de95c emoticon
T InputChatThemeUniqueGift 87e5dfe4 slug
T StarGiftUpgradePrice 99ea331d date,upgrade_stars
T GroupCallMessage 1a8afc7e id,from_id,date,message,paid_message_stars,from_admin
T GroupCallDonor ee430c85 stars,peer_id,top,my
N phone GroupCallStars 9d1dbd26 total_stars,top_donors,chats,users
T RecentStory 711d692d max_id,live
T AuctionBidLevel 310240cc pos,amount,date
T StarGiftAuctionStateNotModified fe333952 
T StarGiftAuctionState 771a4e66 version,start_date,end_date,min_bid_amount,bid_levels,top_bidders,next_round_at,last_gift_num,gifts_left,current_round,total_rounds,rounds
T StarGiftAuctionStateFinished 972dabbf start_date,end_date,average_price,listed_count,fragment_listed_count,fragment_listed_url
T StarGiftAuctionUserState 2eeed1c4 acquired_count,bid_amount,bid_date,min_bid_amount,bid_peer,returned
N payments StarGiftAuctionState 6b39f4ec gift,state,user_state,timeout,users,chats
T StarGiftAuctionAcquiredGift 42b00348 peer,date,bid_amount,round,pos,message,gift_num,name_hidden
N payments StarGiftAuctionAcquiredGifts 7d5bd1f0 gifts,users,chats
T StarGiftActiveAuctionState d31bc45d gift,state,user_state
N payments StarGiftActiveAuctionsNotModified db33dad0 
N payments StarGiftActiveAuctions aef6abbc auctions,users,chats
T InputStarGiftAuction 2e16c98 gift_id
T InputStarGiftAuctionSlug 7ab58308 slug
T Passkey 98613ebf id,name,date,software_emoji_id,last_usage_date
N account Passkeys f8e0aa1c passkeys
N account PasskeyRegistrationOptions e16b5ce1 options
N auth PasskeyLoginOptions e2037789 options
T InputPasskeyResponseRegister 3e63935c client_data,attestation_data
T InputPasskeyResponseLogin c31fc14a client_data,authenticator_data,signature,user_handle
T InputPasskeyCredentialPublicKey 3c27b78f id,raw_id,response
T StarGiftBackground aff56398 center_color,edge_color,text_color
T StarGiftAuctionRound 3aae0528 num,duration
T StarGiftAuctionRoundExtendable aa021e5 num,duration,extend_top,extend_window
N payments StarGiftUpgradeAttributes 46c6e36f attributes
N messages EmojiGameOutcome da2ad647 seed,stake_ton_amount,ton_amount
N messages EmojiGameUnavailable 59e65335 
N messages EmojiGameDiceInfo 44e56023 game_hash,prev_stake,current_streak,params,plays_left
T StarGiftAttributeRarity 36437737 permille
T StarGiftAttributeRarityUncommon dbce6389 
T StarGiftAttributeRarityRare f08d516b 
T StarGiftAttributeRarityEpic 78fbf3a8 
T StarGiftAttributeRarityLegendary cef7e7a8 
T KeyboardButtonStyle 4fdd3430 icon,bg_primary,bg_danger,bg_success
T InputMessageReadMetric 402b4495 msg_id,view_id,time_in_view_ms,active_time_in_view_ms,height_to_viewport_ratio_permille,seen_range_ratio_permille
N bots ExportedBotToken 3c60b621 token
N bots RequestedButton f13bbcd7 webapp_req_id
N messages ComposedMessageWithAI 90d7adfa result_text,diff_text
N stats PollStats 2999beed votes_graph
T InputAiComposeToneDefault 1fe9a9bf tone
T InputAiComposeToneID 773c080 id,access_hash
T InputAiComposeToneSlug 1fa01357 slug
T InputAiComposeToneSingleUse e0c35af custom_prompt
T AiComposeTone cff63ea9 id,access_hash,slug,title,emoji_id,prompt,installs_count,author_id,example_english,creator
T AiComposeToneDefault 9bad6414 tone,emoji_id,title
N aicompose TonesNotModified c1f46103 
N aicompose Tones 6c9d0efe hash,tones,users
T AiComposeToneExample f1d628ec from,to
N bots AccessSettings dd1fbf93 add_users,restricted
N messages ChatInviteJoinResultOk 445663a7 updates
N messages ChatInviteJoinResultWebView 61ca29d3 bot_id,query_id,users
T JoinChatBotResultApproved ae152a69 
T JoinChatBotResultDeclined efa0194 
T JoinChatBotResultQueued 98a3a840 
T JoinChatBotResultWebView d6e3b813 url
T WebDomainException 933ca597 domain,url,title,favicon
N account WebBrowserSettingsNotModified c31c8f4e 
N account WebBrowserSettings 79eb8cb3 external_exceptions,inapp_exceptions,hash,open_external_browser,display_close_button
T InputRichFilePhoto 9b00622b id,photo
T InputRichFileDocument 83281dbd id,document
T InputRichMessage e4c449fc blocks,photos,documents,users,rtl,noautolink
T InputRichMessageHTML dacb836a html,files,rtl,noautolink
T InputRichMessageMarkdown 4b572c markdown,files,rtl,noautolink
T RichMessage baf39d8b blocks,photos,documents,rtl,part
T CommunityPeer 76141ebd peer,visible,can_view_history
T CommunityPeerRequest 7beafa85 peer,requested_by,date,visible
N communities PeerLinkRequests 2244afad total_count,requests,chats,users,next_offset
T EphemeralMessage dd27bee9 id,from_id,receiver_id,date,message,peer_id,top_msg_id,entities,media,reply_markup,reply_to,rich_message,chat_instance,anchor_msg_id,out,welcome_template,invert_media,noforwards
N communities ParticipantJoinedChats 8d78512a creator_chat_ids,joined_chat_ids,chats,users
N messages TranslatedRichMessage 4203998f result
N messages ComposedRichMessageWithAI 4c4537c8 result
T ButtonTypeDefault c9dd90e9 
T ButtonTypeRequestPhone df3d36f9 
T ButtonTypeRequestGeoLocation 9beee140 
T ButtonTypeRequestPoll aacfff84 quiz
T ButtonTypeRequestPeer 4f58a237 button_id,peer_type,max_quantity
T InputButtonTypeRequestPeer 3fe268fe button_id,peer_type,max_quantity,name_requested,username_requested,photo_requested
T ButtonTypeSimpleWebView c01a597a url
T InlineButtonTypeUrl eca4f8d4 url
T InlineButtonTypeUrlAuth bfd02da2 url,button_id,fwd_text
T InputInlineButtonTypeUrlAuth 9961bcb4 url,fwd_text,bot,request_write_access
T InlineButtonTypeWebView 3bcab5b4 url
T InlineButtonTypeCallback 2955bc38 data,requires_password
T InlineButtonTypeGame 5cd3709d 
T InlineButtonTypeBuy 48bad7a5 
T InlineButtonTypeSwitchInline 93773ff5 query,peer_types,same_peer
T InlineButtonTypeUserProfile 3fa33fcf user_id
T InputInlineButtonTypeUserProfile 53f3ce5a user_id
T InlineButtonTypeCopy b41d3272 copy_text
T InlineButtonTypeDisabled a438619d 
T KeyboardInlineButton 11c1a322 text,type,style
T KeyboardInlineButtonRow 19420af6 buttons
T RichButtonStyle 3c610bd bg_primary,bg_danger,bg_success,link
T PageButton 692a5488 text,type,style
N ephemeral WelcomeMessagesNotModified 59ffdb31 
N ephemeral WelcomeMessages 104fc872 hash,messages
T CurrencyRate 30d9743c currency,rate
N payments CurrencyRates bbcce4c2 rates
N toncenter ApiResponse ac8dfe19 response
N toncenter StreamingUrl 19887601 url,expires
T OnrampMethodAvailability 9ec8c6a8 payment_method,available
T OnrampProviderInfo dc27582 id,name,crypto_currencies,supports_base_currencies,supports_limits,supports_quote
T OnrampAvailability f9c84973 country_code,methods,state,allowed,buy_allowed
T OnrampLimits 7be2677e base_currency,base_min_amount,base_max_amount,crypto_min_amount,crypto_max_amount,payment_method
T OnrampQuote 7a8011e9 base_currency,base_amount,crypto_currency,crypto_amount,crypto_price,fee_amount,extra_fee_amount,network_fee_amount,total_amount,payment_method,expires_date
T OnrampSession d1e42e24 provider,session_id,url,expires_date
T WalletStateEmpty 9cb9b2ec creating
T WalletState 95c5346b address,public_key,balance,backup_enabled,can_export_phrase,can_enable_backup
T WalletUserAddress fe78eecc address,public_key,user_id
N wallet UserAddresses 928e7b55 addresses,users
T WalletTransactionPeerUser d4ea706d user_id,address,domain
T WalletTransactionPeerAddress 62cc1bc address,domain
T WalletTransactionPeerOnramp e595186e address,provider_name,domain
T WalletTransactionPeerUnsupported 728bed5a 
T WalletTransactionPeerChannel 54e70c31 channel_id,address,domain
T WalletTransactionPeerTelegramGift f4729499 own_profile
T WalletTransaction 952dc143 id,amount,fee,date,peer,comment,tx_hash,nft,incoming,gasless,failed,key_change,comment_encrypted
N wallet Transactions 4322d5a5 balance,transactions,chats,users,next_offset
N wallet SecretPhraseParts e6d0ef01 token,dcs
N wallet EncryptedSecretPhrasePart 18e82537 data
N wallet HolderDc f9d612ef dc,public_key
N wallet ProofChallenge 99e41707 payload,expires,domain
T WalletOwnershipProof 60bccb0d timestamp,signature
T InputWalletNew 63a440dc 
T InputWalletImported 66a66a3b public_key,proof,anchor_public_key
T TonConnectManifest 12229264 url,name,icon
T TonConnectSession 126556c6 id,dapp_client_id,nonce,date,client_id,manifest,manifest_error,pending,closing,closed
N wallet TonConnectChallenge 4bc89693 challenge,event_id
T TonConnectNextEventId 582464e3 event_id
T TonConnectRequest a15f8513 session_id,msg_id,body,expires,topic,trace_id
N wallet TonConnectPending 85c0f124 session,requests
N wallet TonConnectSessions e1f6896 sessions
N wallet ExistingBalance bde90a8d url,has_balance
N wallet NftAttribute 4c1ef10e trait_type,value
N wallet NftItem 173dfaf3 address,owner_address,index,collection_address,name,description,image,image_small,content_url,lottie,attributes,extra,gift
N wallet NftItems 794d486f items,next_offset
N auth FirebasePnvIntent df5ac00c nonce,digital_credential_payload
T InputTonConnectOauthSession 629f66ce session_id,challenge_answer,body,proof
T ExportedNoPaidMessagesToken 695dd042 token,url,expires
T ShareThemeDefault 95ace84f 
T ShareThemeEmojiBackdrop 64b334e1 backdrop_id,emojis
T ShareThemeGift ebece66d stargift
T InputShareThemeGift 3fb92b5b stargift
T ShareThemeBackdropOption 45c1d652 backdrop_id,name,center_color,edge_color,pattern_color,text_color
T ShareThemeBackdropsNotModified 7a3f6dff 
T ShareThemeBackdrops aaeadce0 hash,backdrops
T InputWalletCardSticker 57df45a7 coordinates,nft_address
N wallet CardSticker f3010cba coordinates,nft
N wallet Card 8ed043b1 address,balance,stickers,bg_nft_item
N payments StarGiftDepositPayload 725bb4eb nft_address,payload,amount
T UserWallet 454d2737 address,balance,public_key,state_init
T WidgetQueryTypeData 16d8cf0b with_wallet
T WidgetQueryTypeSignData 192047dc wallet,sign_data
T WidgetQueryTypeSentTransaction ff3b33b4 wallet,msg_hash
N messages BotWidgetQueryAnswer 95b73023 result
N messages WidgetPublicDataNotModified b9196e57 period
N messages WidgetPublicData 4493bff hash,data,period
F - InvokeAfterMsgRequest cb9f372d msg_id,query
F - InvokeAfterMsgsRequest 3dc4b4f0 msg_ids,query
F - InitConnectionRequest c1cd5ea9 api_id,device_model,system_version,app_version,system_lang_code,lang_pack,lang_code,query,proxy,params
F - InvokeWithLayerRequest da9b0d0d layer,query
F - InvokeWithoutUpdatesRequest bf9459b7 query
F - InvokeWithMessagesRangeRequest 365275f2 range,query
F - InvokeWithTakeoutRequest aca9fd2e takeout_id,query
F - InvokeWithBusinessConnectionRequest dd289f8e connection_id,query
F - InvokeWithGooglePlayIntegrityRequest 1df92984 nonce,token,query
F - InvokeWithApnsSecretRequest 0dae54f8 nonce,secret,query
F - InvokeWithReCaptchaRequest adbb0f94 token,query
F auth SendCodeRequest a677244f phone_number,api_id,api_hash,settings
F auth SignUpRequest aac7b717 phone_number,phone_code_hash,first_name,last_name,no_joined_notifications
F auth SignInRequest 8d52a951 phone_number,phone_code_hash,phone_code,email_verification
F auth LogOutRequest 3e72ba19 
F auth ResetAuthorizationsRequest 9fab0d1a 
F auth ExportAuthorizationRequest e5bfffcd dc_id
F auth ImportAuthorizationRequest a57a7dad id,bytes
F auth BindTempAuthKeyRequest cdd42a05 perm_auth_key_id,nonce,expires_at,encrypted_message
F auth ImportBotAuthorizationRequest 67a3ff2c flags,api_id,api_hash,bot_auth_token
F auth CheckPasswordRequest d18b4d16 password
F auth RequestPasswordRecoveryRequest d897bc66 
F auth RecoverPasswordRequest 37096c70 code,new_settings
F auth ResendCodeRequest cae47523 phone_number,phone_code_hash,reason
F auth CancelCodeRequest 1f040578 phone_number,phone_code_hash
F auth DropTempAuthKeysRequest 8e48a188 except_auth_keys
F auth ExportLoginTokenRequest b7e085fe api_id,api_hash,except_ids
F auth ImportLoginTokenRequest 95ac5ce4 token
F auth AcceptLoginTokenRequest e894ad4d token
F auth CheckRecoveryPasswordRequest d36bf79 code
F auth ImportWebTokenAuthorizationRequest 2db873a9 api_id,api_hash,web_auth_token
F auth RequestFirebaseSmsRequest 8e39261e phone_number,phone_code_hash,safety_net_token,play_integrity_token,ios_push_secret
F auth ResetLoginEmailRequest 7e960193 phone_number,phone_code_hash
F auth ReportMissingCodeRequest cb9deff6 phone_number,phone_code_hash,mnc
F auth CheckPaidAuthRequest 56e59f9c phone_number,phone_code_hash,form_id
F auth InitPasskeyLoginRequest 518ad0b7 api_id,api_hash
F auth FinishPasskeyLoginRequest 9857ad07 credential,from_dc_id,from_auth_key_id
F auth CancelWebTokenAuthorizationRequest 490dada1 web_auth_token
F auth InitFirebasePnvLoginRequest 644f15c0 api_id,api_hash,except_ids
F auth FinishFirebasePnvLoginRequest 2c85094c google_token
F auth FirebasePnvSignUpRequest 783f6b56 first_name,last_name,no_joined_notifications
F account RegisterDeviceRequest ec86017a token_type,token,app_sandbox,secret,other_uids,no_muted
F account UnregisterDeviceRequest 6a0d3206 token_type,token,other_uids
F account UpdateNotifySettingsRequest 84be5b93 peer,settings
F account GetNotifySettingsRequest 12b3ad31 peer
F account ResetNotifySettingsRequest db7e1747 
F account UpdateProfileRequest 78515775 first_name,last_name,about
F account UpdateStatusRequest 6628562c offline
F account GetWallPapersRequest 7967d36 hash
F account ReportPeerRequest c5ba3d86 peer,reason,message
F account CheckUsernameRequest 2714d86c username
F account UpdateUsernameRequest 3e0bdd7c username
F account GetPrivacyRequest dadbc950 key
F account SetPrivacyRequest c9f81ce8 key,rules
F account DeleteAccountRequest a2c0cf74 reason,password
F account GetAccountTTLRequest 8fc711d 
F account SetAccountTTLRequest 2442485e ttl
F account SendChangePhoneCodeRequest 82574ae5 phone_number,settings
F account ChangePhoneRequest 70c32edb phone_number,phone_code_hash,phone_code
F account UpdateDeviceLockedRequest 38df3532 period
F account GetAuthorizationsRequest e320c158 
F account ResetAuthorizationRequest df77f3bc hash
F account GetPasswordRequest 548a30f5 
F account GetPasswordSettingsRequest 9cd4eaf9 password
F account UpdatePasswordSettingsRequest a59b102f password,new_settings
F account SendConfirmPhoneCodeRequest 1b3faa88 hash,settings
F account ConfirmPhoneRequest 5f2178c3 phone_code_hash,phone_code
F account GetTmpPasswordRequest 449e0b51 password,period
F account GetWebAuthorizationsRequest 182e6d6f 
F account ResetWebAuthorizationRequest 2d01b9ef hash
F account ResetWebAuthorizationsRequest 682d2594 
F account GetAllSecureValuesRequest b288bc7d 
F account GetSecureValueRequest 73665bc2 types
F account SaveSecureValueRequest 899fe31d value,secure_secret_id
F account DeleteSecureValueRequest b880bc4b types
F account GetAuthorizationFormRequest a929597a bot_id,scope,public_key
F account AcceptAuthorizationRequest f3ed4c73 bot_id,scope,public_key,value_hashes,credentials
F account SendVerifyPhoneCodeRequest a5a356f9 phone_number,settings
F account VerifyPhoneRequest 4dd3a7f6 phone_number,phone_code_hash,phone_code
F account SendVerifyEmailCodeRequest 98e037bb purpose,email
F account VerifyEmailRequest 32da4cf purpose,verification
F account InitTakeoutSessionRequest 8ef3eab0 file_max_size,contacts,message_users,message_chats,message_megagroups,message_channels,files
F account FinishTakeoutSessionRequest 1d2652ee success
F account ConfirmPasswordEmailRequest 8fdf1920 code
F account ResendPasswordEmailRequest 7a7f2a15 
F account CancelPasswordEmailRequest c1cbd5b6 
F account GetContactSignUpNotificationRequest 9f07c728 
F account SetContactSignUpNotificationRequest cff43f61 silent
F account GetNotifyExceptionsRequest 53577479 peer,compare_sound,compare_stories
F account GetWallPaperRequest fc8ddbea wallpaper
F account UploadWallPaperRequest e39a8f03 file,mime_type,settings,for_chat
F account SaveWallPaperRequest 6c5a5b37 wallpaper,unsave,settings
F account InstallWallPaperRequest feed5769 wallpaper,settings
F account ResetWallPapersRequest bb3b9804 
F account GetAutoDownloadSettingsRequest 56da0b3f 
F account SaveAutoDownloadSettingsRequest 76f36233 settings,low,high
F account UploadThemeRequest 1c3db333 file,file_name,mime_type,thumb
F account CreateThemeRequest 652e4400 slug,title,document,settings
F account UpdateThemeRequest 2bf40ccc format,theme,slug,title,document,settings
F account SaveThemeRequest f257106c theme,unsave
F account InstallThemeRequest c727bb3b theme,format,base_theme,dark
F account GetThemeRequest 3a5869ec format,theme
F account GetThemesRequest 7206e458 format,hash
F account SetContentSettingsRequest b574b16b sensitive_enabled
F account GetContentSettingsRequest 8b9b4dae 
F account GetMultiWallPapersRequest 65ad71dc wallpapers
F account GetGlobalPrivacySettingsRequest eb2b4cf6 
F account SetGlobalPrivacySettingsRequest 1edaaac2 settings
F account ReportProfilePhotoRequest fa8cc6f5 peer,photo_id,reason,message
F account ResetPasswordRequest 9308ce1b 
F account DeclinePasswordResetRequest 4c9409f6 
F account GetChatThemesRequest d638de89 hash
F account SetAuthorizationTTLRequest bf899aa0 authorization_ttl_days
F account ChangeAuthorizationSettingsRequest 40f48462 hash,encrypted_requests_disabled,call_requests_disabled,confirmed
F account GetSavedRingtonesRequest e1902288 hash
F account SaveRingtoneRequest 3dea5b03 id,unsave
F account UploadRingtoneRequest 831a83a2 file,file_name,mime_type
F account UpdateEmojiStatusRequest fbd3de6b emoji_status
F account GetDefaultEmojiStatusesRequest d6753386 hash
F account GetRecentEmojiStatusesRequest f578105 hash
F account ClearRecentEmojiStatusesRequest 18201aae 
F account ReorderUsernamesRequest ef500eab order
F account ToggleUsernameRequest 58d6b376 username,active
F account GetDefaultProfilePhotoEmojisRequest e2750328 hash
F account GetDefaultGroupPhotoEmojisRequest 915860ae hash
F account GetAutoSaveSettingsRequest adcbbcda 
F account SaveAutoSaveSettingsRequest d69b8361 settings,peer,users,chats,broadcasts
F account DeleteAutoSaveExceptionsRequest 53bc0020 
F account InvalidateSignInCodesRequest ca8ae8ba codes
F account UpdateColorRequest 684d214e color,for_profile
F account GetDefaultBackgroundEmojisRequest a60ab9ce hash
F account GetChannelDefaultEmojiStatusesRequest 7727a7d5 hash
F account GetChannelRestrictedStatusEmojisRequest 35a9e0d5 hash
F account UpdateBusinessWorkHoursRequest 4b00e066 business_work_hours
F account UpdateBusinessLocationRequest 9e6b131a geo_point,address
F account UpdateBusinessGreetingMessageRequest 66cdafc4 message
F account UpdateBusinessAwayMessageRequest a26a7fa5 message
F account UpdateConnectedBotRequest 66a08c7e bot,recipients,rights,deleted
F account GetConnectedBotsRequest 4ea4c80f 
F account GetBotBusinessConnectionRequest 76a86270 connection_id
F account UpdateBusinessIntroRequest a614d034 intro
F account ToggleConnectedBotPausedRequest 646e1097 peer,paused
F account DisablePeerConnectedBotRequest 5e437ed9 peer
F account UpdateBirthdayRequest cc6e0c11 birthday
F account CreateBusinessChatLinkRequest 8851e68e link
F account EditBusinessChatLinkRequest 8c3410af slug,link
F account DeleteBusinessChatLinkRequest 60073674 slug
F account GetBusinessChatLinksRequest 6f70dde1 
F account ResolveBusinessChatLinkRequest 5492e5ee slug
F account UpdatePersonalChannelRequest d94305e0 channel
F account ToggleSponsoredMessagesRequest b9d9a38d enabled
F account GetReactionsNotifySettingsRequest 6dd654c 
F account SetReactionsNotifySettingsRequest 316ce548 settings
F account GetCollectibleEmojiStatusesRequest 2e7b4543 hash
F account GetPaidMessagesRevenueRequest 19ba4a67 user_id,parent_peer
F account ToggleNoPaidMessagesExceptionRequest fe2eda76 user_id,parent_peer,refund_charged,require_payment
F account SetMainProfileTabRequest 5dee78b0 tab
F account SaveMusicRequest b26732a9 id,after_id,unsave
F account GetSavedMusicIdsRequest e09d5faf hash
F account GetUniqueGiftChatThemesRequest e42ce9c9 offset,limit,hash
F account InitPasskeyRegistrationRequest 429547e8 
F account RegisterPasskeyRequest 55b41fd6 credential
F account GetPasskeysRequest ea1f0c52 
F account DeletePasskeyRequest f5b5563f id
F account ConfirmBotConnectionRequest 67ed1f68 bot_id
F account GetWebBrowserSettingsRequest 56655768 hash
F account UpdateWebBrowserSettingsRequest 9adf82fe open_external_browser,display_close_button
F account ToggleWebBrowserSettingsExceptionRequest 60ed4229 url,open_external_browser,delete
F account DeleteWebBrowserSettingsExceptionsRequest 86a0765d 
F users GetUsersRequest d91a548 id
F users GetFullUserRequest b60f5918 id
F users SetSecureValueErrorsRequest 90c894b5 id,errors
F users GetRequirementsToContactRequest d89a83a3 id
F users GetSavedMusicRequest 788d7fe3 id,offset,limit,hash
F users GetSavedMusicByIDRequest 7573a4e9 id,documents
F users SuggestBirthdayRequest fc533372 id,birthday
F contacts GetContactIDsRequest 7adc669d hash
F contacts GetStatusesRequest c4a353ee 
F contacts GetContactsRequest 5dd69e12 hash
F contacts ImportContactsRequest 2c800be5 contacts
F contacts DeleteContactsRequest 96a0e00 id
F contacts DeleteByPhonesRequest 1013fd9e phones
F contacts BlockRequest 2e2e8734 id,my_stories_from
F contacts UnblockRequest b550d328 id,my_stories_from
F contacts GetBlockedRequest 9a868f80 offset,limit,my_stories_from
F contacts SearchRequest 5f58d0f q,limit,broadcasts,bots
F contacts ResolveUsernameRequest 725afbbc username,referer
F contacts GetTopPeersRequest 973478b6 offset,limit,hash,correspondents,bots_pm,bots_inline,phone_calls,forward_users,forward_chats,groups,channels,bots_app,bots_guestchat
F contacts ResetTopPeerRatingRequest 1ae373ac category,peer
F contacts ResetSavedRequest 879537f1 
F contacts GetSavedRequest 82f1e39f 
F contacts ToggleTopPeersRequest 8514bdda enabled
F contacts AddContactRequest d9ba2e54 id,first_name,last_name,phone,note,add_phone_privacy_exception
F contacts AcceptContactRequest f831a20f id
F contacts GetLocatedRequest d348bc44 geo_point,self_expires,background
F contacts BlockFromRepliesRequest 29a8962c msg_id,delete_message,delete_history,report_spam
F contacts ResolvePhoneRequest 8af94344 phone
F contacts ExportContactTokenRequest f8654027 
F contacts ImportContactTokenRequest 13005788 token
F contacts EditCloseFriendsRequest ba6705f0 id
F contacts SetBlockedRequest 94c65c76 id,limit,my_stories_from
F contacts GetBirthdaysRequest daeda864 
F contacts GetSponsoredPeersRequest b6c8c393 q
F contacts UpdateContactNoteRequest 139f63fb id,note
F contacts ExportNoPaidMessagesTokenRequest 83c586ae revoke,temporary
F contacts ImportNoPaidMessagesTokenRequest 35a7c6ca user_id,token
F messages GetMessagesRequest 63c66506 id
F messages GetDialogsRequest a0f4cb4f offset_date,offset_id,offset_peer,limit,hash,folder_id,exclude_pinned
F messages GetHistoryRequest 4423e6c5 peer,offset_id,offset_date,add_offset,limit,max_id,min_id,hash
F messages SearchRequest 29ee847a peer,q,filter,min_date,max_date,offset_id,add_offset,limit,max_id,min_id,hash,from_id,saved_peer_id,saved_reaction,top_msg_id
F messages ReadHistoryRequest e306d3a peer,max_id
F messages DeleteHistoryRequest b08f922a peer,max_id,min_date,max_date,just_clear,revoke
F messages DeleteMessagesRequest e58e95d2 id,revoke
F messages ReceivedMessagesRequest 5a954c0 max_id
F messages SetTypingRequest 58943ee2 peer,action,top_msg_id
F messages SendMessageRequest fef48f62 peer,message,random_id,reply_to,reply_markup,entities,schedule_date,schedule_repeat_period,send_as,quick_reply_shortcut,effect,allow_paid_stars,suggested_post,rich_message,no_webpage,silent,background,clear_draft,noforwards,update_stickersets_order,invert_media,allow_paid_floodskip
F messages SendMediaRequest 330e77f peer,media,message,random_id,reply_to,reply_markup,entities,schedule_date,schedule_repeat_period,send_as,quick_reply_shortcut,effect,allow_paid_stars,suggested_post,silent,background,clear_draft,noforwards,update_stickersets_order,invert_media,allow_paid_floodskip
F messages ForwardMessagesRequest 13704a7c from_peer,id,random_id,to_peer,top_msg_id,reply_to,schedule_date,schedule_repeat_period,send_as,quick_reply_shortcut,effect,video_timestamp,allow_paid_stars,suggested_post,silent,background,with_my_score,drop_author,drop_media_captions,noforwards,allow_paid_floodskip,from_ephemeral
F messages ReportSpamRequest cf1592db peer
F messages GetPeerSettingsRequest efd9a6a2 peer
F messages ReportRequest fc78af9b peer,id,option,message
F messages GetChatsRequest 49e9528f id
F messages GetFullChatRequest aeb00b34 chat_id
F messages EditChatTitleRequest 73783ffd chat_id,title
F messages EditChatPhotoRequest 35ddd674 chat_id,photo
F messages AddChatUserRequest cbc6d107 chat_id,user_id,fwd_limit
F messages DeleteChatUserRequest a2185cab chat_id,user_id,revoke_history
F messages CreateChatRequest 92ceddd4 users,title,ttl_period
F messages GetDhConfigRequest 26cf8950 version,random_length
F messages RequestEncryptionRequest f64daf43 user_id,random_id,g_a
F messages AcceptEncryptionRequest 3dbc0415 peer,g_b,key_fingerprint
F messages DiscardEncryptionRequest f393aea0 chat_id,delete_history
F messages SetEncryptedTypingRequest 791451ed peer,typing
F messages ReadEncryptedHistoryRequest 7f4b690a peer,max_date
F messages SendEncryptedRequest 44fa7a15 peer,random_id,data,silent
F messages SendEncryptedFileRequest 5559481d peer,random_id,data,file,silent
F messages SendEncryptedServiceRequest 32d439a4 peer,random_id,data
F messages ReceivedQueueRequest 55a5bb66 max_qts
F messages ReportEncryptedSpamRequest 4b0c8c0f peer
F messages ReadMessageContentsRequest 36a73f77 id
F messages GetStickersRequest d5a5d3a1 emoticon,hash
F messages GetAllStickersRequest b8a0a1a8 hash
F messages GetWebPagePreviewRequest 570d6f6f message,entities
F messages ExportChatInviteRequest a455de90 peer,expire_date,usage_limit,title,subscription_pricing,legacy_revoke_permanent,request_needed
F messages CheckChatInviteRequest 3eadb1bb hash
F messages ImportChatInviteRequest de91436e hash
F messages GetStickerSetRequest c8a0ec74 stickerset,hash
F messages InstallStickerSetRequest c78fe460 stickerset,archived
F messages UninstallStickerSetRequest f96e55de stickerset
F messages StartBotRequest e6df7378 bot,peer,random_id,start_param
F messages GetMessagesViewsRequest 5784d3e1 peer,id,increment
F messages EditChatAdminRequest a85bd1c2 chat_id,user_id,is_admin
F messages MigrateChatRequest a2875319 chat_id
F messages SearchGlobalRequest 6126a43c q,filter,min_date,max_date,offset_rate,offset_peer,offset_id,limit,folder_id,community,broadcasts_only,groups_only,users_only
F messages ReorderStickerSetsRequest 78337739 order,masks,emojis
F messages GetDocumentByHashRequest b1f2061f sha256,size,mime_type
F messages GetSavedGifsRequest 5cf09635 hash
F messages SaveGifRequest 327a30cb id,unsave
F messages GetInlineBotResultsRequest 514e999d bot,peer,query,offset,geo_point
F messages SetInlineBotResultsRequest bb12a419 query_id,results,cache_time,next_offset,switch_pm,switch_webview,gallery,private
F messages SendInlineBotResultRequest c0cf7646 peer,random_id,query_id,id,reply_to,schedule_date,send_as,quick_reply_shortcut,allow_paid_stars,silent,background,clear_draft,hide_via
F messages GetMessageEditDataRequest fda68d36 peer,id
F messages EditMessageRequest b106e66c peer,id,message,media,reply_markup,entities,schedule_date,schedule_repeat_period,quick_reply_shortcut_id,rich_message,no_webpage,invert_media
F messages EditInlineBotMessageRequest a423bb51 id,message,media,reply_markup,entities,rich_message,no_webpage,invert_media
F messages GetBotCallbackAnswerRequest 9342ca07 peer,msg_id,data,password,game
F messages SetBotCallbackAnswerRequest d58f130a query_id,cache_time,message,url,alert
F messages GetPeerDialogsRequest e470bcfd peers
F messages SaveDraftRequest ad0fa15c peer,message,reply_to,entities,media,effect,suggested_post,rich_message,no_webpage,invert_media
F messages GetAllDraftsRequest 6a3f8d65 
F messages GetFeaturedStickersRequest 64780b14 hash
F messages ReadFeaturedStickersRequest 5b118126 id
F messages GetRecentStickersRequest 9da9403b hash,attached
F messages SaveRecentStickerRequest 392718f8 id,unsave,attached
F messages ClearRecentStickersRequest 8999602d attached
F messages GetArchivedStickersRequest 57f17692 offset_id,limit,masks,emojis
F messages GetMaskStickersRequest 640f82b8 hash
F messages GetAttachedStickersRequest cc5b67cc media
F messages SetGameScoreRequest 8ef8ecc0 peer,id,user_id,score,edit_message,force
F messages SetInlineGameScoreRequest 15ad9f64 id,user_id,score,edit_message,force
F messages GetGameHighScoresRequest e822649d peer,id,user_id
F messages GetInlineGameHighScoresRequest f635e1b id,user_id
F messages GetCommonChatsRequest e40ca104 user_id,max_id,limit
F messages GetWebPageRequest 8d9692a3 url,hash
F messages ToggleDialogPinRequest a731e257 peer,pinned
F messages ReorderPinnedDialogsRequest 3b1adf37 folder_id,order,force
F messages GetPinnedDialogsRequest d6b94df2 folder_id
F messages SetBotShippingResultsRequest e5f672fa query_id,error,shipping_options
F messages SetBotPrecheckoutResultsRequest 9c2dd95 query_id,error,success
F messages UploadMediaRequest 14967978 peer,media,business_connection_id
F messages SendScreenshotNotificationRequest a1405817 peer,reply_to,random_id
F messages GetFavedStickersRequest 4f1aaa9 hash
F messages FaveStickerRequest b9ffc55b id,unfave
F messages GetUnreadMentionsRequest f107e790 peer,offset_id,add_offset,limit,max_id,min_id,top_msg_id
F messages ReadMentionsRequest 36e5bf4d peer,top_msg_id
F messages GetRecentLocationsRequest 702a40e0 peer,limit,hash
F messages SendMultiMediaRequest 1bf89d74 peer,multi_media,reply_to,schedule_date,send_as,quick_reply_shortcut,effect,allow_paid_stars,silent,background,clear_draft,noforwards,update_stickersets_order,invert_media,allow_paid_floodskip
F messages UploadEncryptedFileRequest 5057c497 peer,file
F messages SearchStickerSetsRequest 35705b8a q,hash,exclude_featured
F messages GetSplitRangesRequest 1cff7e08 
F messages MarkDialogUnreadRequest 8c5006f8 peer,parent_peer,unread
F messages GetDialogUnreadMarksRequest 21202222 parent_peer
F messages ClearAllDraftsRequest 7e58ee9c 
F messages UpdatePinnedMessageRequest d2aaf7ec peer,id,silent,unpin,pm_oneside
F messages SendVoteRequest 10ea6184 peer,msg_id,options
F messages GetPollResultsRequest eda3e33b peer,msg_id,poll_hash
F messages GetOnlinesRequest 6e2be050 peer
F messages EditChatAboutRequest def60797 peer,about
F messages EditChatDefaultBannedRightsRequest a5866b41 peer,banned_rights
F messages GetEmojiKeywordsRequest 35a0e062 lang_code
F messages GetEmojiKeywordsDifferenceRequest 1508b6af lang_code,from_version
F messages GetEmojiKeywordsLanguagesRequest 4e9963b2 lang_codes
F messages GetEmojiURLRequest d5b10c26 lang_code
F messages GetSearchCountersRequest 1bbcf300 peer,filters,saved_peer_id,top_msg_id
F messages RequestUrlAuthRequest 894cc99c peer,msg_id,button_id,url,in_app_origin
F messages AcceptUrlAuthRequest 18dd4e92 peer,msg_id,button_id,url,match_code,tonconnect_session,write_allowed,share_phone_number
F messages HidePeerSettingsBarRequest 4facb138 peer
F messages GetScheduledHistoryRequest f516760b peer,hash
F messages GetScheduledMessagesRequest bdbb0464 peer,id
F messages SendScheduledMessagesRequest bd38850a peer,id
F messages DeleteScheduledMessagesRequest 59ae2b16 peer,id
F messages GetPollVotesRequest b86e380e peer,id,limit,option,offset
F messages ToggleStickerSetsRequest b5052fea stickersets,uninstall,archive,unarchive
F messages GetDialogFiltersRequest efd48c89 
F messages GetSuggestedDialogFiltersRequest a29cd42c 
F messages UpdateDialogFilterRequest 1ad4a04a id,filter
F messages UpdateDialogFiltersOrderRequest c563c1e4 order
F messages GetOldFeaturedStickersRequest 7ed094a1 offset,limit,hash
F messages GetRepliesRequest 22ddd30c peer,msg_id,offset_id,offset_date,add_offset,limit,max_id,min_id,hash
F messages GetDiscussionMessageRequest 446972fd peer,msg_id
F messages ReadDiscussionRequest f731a9f4 peer,msg_id,read_max_id
F messages UnpinAllMessagesRequest 62dd747 peer,top_msg_id,saved_peer_id
F messages DeleteChatRequest 5bd0ee50 chat_id
F messages DeletePhoneCallHistoryRequest f9cbe409 revoke
F messages CheckHistoryImportRequest 43fe19f3 import_head
F messages InitHistoryImportRequest 34090c3b peer,file,media_count
F messages UploadImportedMediaRequest 2a862092 peer,import_id,file_name,media
F messages StartHistoryImportRequest b43df344 peer,import_id
F messages GetExportedChatInvitesRequest a2b5a3f6 peer,admin_id,limit,offset_date,offset_link,revoked
F messages GetExportedChatInviteRequest 73746f5c peer,link
F messages EditExportedChatInviteRequest bdca2f75 peer,link,expire_date,usage_limit,request_needed,title,revoked
F messages DeleteRevokedExportedChatInvitesRequest 56987bd5 peer,admin_id
F messages DeleteExportedChatInviteRequest d464a42b peer,link
F messages GetAdminsWithInvitesRequest 3920e6ef peer
F messages GetChatInviteImportersRequest df04dd4e peer,offset_date,offset_user,limit,link,q,requested,subscription_expired
F messages SetHistoryTTLRequest b80e5fe4 peer,period
F messages CheckHistoryImportPeerRequest 5dc60f03 peer
F messages SetChatThemeRequest 81202c9 peer,theme
F messages GetMessageReadParticipantsRequest 31c1c44f peer,msg_id
F messages GetSearchResultsCalendarRequest 6aa3f6bd peer,filter,offset_id,offset_date,saved_peer_id
F messages GetSearchResultsPositionsRequest 9c7f2f10 peer,filter,offset_id,limit,saved_peer_id
F messages HideChatJoinRequestRequest 7fe7e815 peer,user_id,approved
F messages HideAllChatJoinRequestsRequest e085f4ea peer,link,approved
F messages ToggleNoForwardsRequest b2081a35 peer,enabled,request_msg_id
F messages SaveDefaultSendAsRequest ccfddf96 peer,send_as
F messages SendReactionRequest d30d78d4 peer,msg_id,reaction,big,add_to_recent
F messages GetMessagesReactionsRequest 8bba90e6 peer,id
F messages GetMessageReactionsListRequest 461b3f48 peer,id,limit,reaction,offset
F messages SetChatAvailableReactionsRequest 864b2581 peer,available_reactions,reactions_limit,paid_enabled
F messages GetAvailableReactionsRequest 18dea0ac hash
F messages SetDefaultReactionRequest 4f47a016 reaction
F messages TranslateTextRequest a5eec345 to_lang,peer,id,text,tone
F messages GetUnreadReactionsRequest bd7f90ac peer,offset_id,add_offset,limit,max_id,min_id,top_msg_id,saved_peer_id
F messages ReadReactionsRequest 9ec44f93 peer,top_msg_id,saved_peer_id
F messages SearchSentMediaRequest 107e31a0 q,filter,limit
F messages GetAttachMenuBotsRequest 16fcc2cb hash
F messages GetAttachMenuBotRequest 77216192 bot
F messages ToggleBotInAttachMenuRequest 69f59d69 bot,enabled,write_allowed
F messages RequestWebViewRequest 269dc2c1 peer,bot,platform,url,start_param,theme_params,reply_to,send_as,from_bot_menu,silent,compact,fullscreen
F messages ProlongWebViewRequest b0d81a83 peer,bot,query_id,reply_to,send_as,silent
F messages RequestSimpleWebViewRequest 413a3e73 bot,platform,url,start_param,theme_params,from_switch_webview,from_side_menu,compact,fullscreen
F messages SendWebViewResultMessageRequest a4314f5 bot_query_id,result
F messages SendWebViewDataRequest dc0242c8 bot,random_id,button_text,data
F messages TranscribeAudioRequest 269e9a49 peer,msg_id
F messages RateTranscribedAudioRequest 7f1d072f peer,msg_id,transcription_id,good
F messages GetCustomEmojiDocumentsRequest d9ab0f54 document_id
F messages GetEmojiStickersRequest fbfca18f hash
F messages GetFeaturedEmojiStickersRequest ecf6736 hash
F messages ReportReactionRequest 3f64c076 peer,id,reaction_peer
F messages GetTopReactionsRequest bb8125ba limit,hash
F messages GetRecentReactionsRequest 39461db2 limit,hash
F messages ClearRecentReactionsRequest 9dfeefb4 
F messages GetExtendedMediaRequest 84f80814 peer,id
F messages SetDefaultHistoryTTLRequest 9eb51445 period
F messages GetDefaultHistoryTTLRequest 658b7188 
F messages SendBotRequestedPeerRequest 6c5cf2a7 peer,button_id,requested_peers,msg_id,webapp_req_id
F messages GetEmojiGroupsRequest 7488ce5b hash
F messages GetEmojiStatusGroupsRequest 2ecd56cd hash
F messages GetEmojiProfilePhotoGroupsRequest 21a548f3 hash
F messages SearchCustomEmojiRequest 2c11c0d7 emoticon,hash
F messages TogglePeerTranslationsRequest e47cb579 peer,disabled
F messages GetBotAppRequest 34fdc5c3 app,hash
F messages RequestAppWebViewRequest 53618bce peer,app,platform,start_param,theme_params,write_allowed,compact,fullscreen
F messages SetChatWallPaperRequest 8ffacae1 peer,wallpaper,settings,id,for_both,revert
F messages SearchEmojiStickerSetsRequest 92b4494c q,hash,exclude_featured
F messages GetSavedDialogsRequest 1e91fc99 offset_date,offset_id,offset_peer,limit,hash,parent_peer,exclude_pinned
F messages GetSavedHistoryRequest 998ab009 peer,offset_id,offset_date,add_offset,limit,max_id,min_id,hash,parent_peer
F messages DeleteSavedHistoryRequest 4dc5085f peer,max_id,parent_peer,min_date,max_date
F messages GetPinnedSavedDialogsRequest d63d94e0 
F messages ToggleSavedDialogPinRequest ac81bbde peer,pinned
F messages ReorderPinnedSavedDialogsRequest 8b716587 order,force
F messages GetSavedReactionTagsRequest 3637e05b hash,peer
F messages UpdateSavedReactionTagRequest 60297dec reaction,title
F messages GetDefaultTagReactionsRequest bdf93428 hash
F messages GetOutboxReadDateRequest 8c4bfe5d peer,msg_id
F messages GetQuickRepliesRequest d483f2a8 hash
F messages ReorderQuickRepliesRequest 60331907 order
F messages CheckQuickReplyShortcutRequest f1d0fbd3 shortcut
F messages EditQuickReplyShortcutRequest 5c003cef shortcut_id,shortcut
F messages DeleteQuickReplyShortcutRequest 3cc04740 shortcut_id
F messages GetQuickReplyMessagesRequest 94a495c3 shortcut_id,hash,id
F messages SendQuickReplyMessagesRequest 6c750de1 peer,shortcut_id,id,random_id
F messages DeleteQuickReplyMessagesRequest e105e910 shortcut_id,id
F messages ToggleDialogFilterTagsRequest fd2dda49 enabled
F messages GetMyStickersRequest d0b5e1fc offset_id,limit
F messages GetEmojiStickerGroupsRequest 1dd840f5 hash
F messages GetAvailableEffectsRequest dea20a39 hash
F messages EditFactCheckRequest 589ee75 peer,msg_id,text
F messages DeleteFactCheckRequest d1da940c peer,msg_id
F messages GetFactCheckRequest b9cdc5ee peer,msg_id
F messages RequestMainWebViewRequest c9e01e7b peer,bot,platform,start_param,theme_params,compact,fullscreen
F messages SendPaidReactionRequest 58bbcb50 peer,msg_id,count,random_id,private
F messages TogglePaidReactionPrivacyRequest 435885b5 peer,msg_id,private
F messages GetPaidReactionPrivacyRequest 472455aa 
F messages ViewSponsoredMessageRequest 269e3643 random_id
F messages ClickSponsoredMessageRequest 8235057e random_id,media,fullscreen
F messages ReportSponsoredMessageRequest 12cbf0c4 random_id,option
F messages GetSponsoredMessagesRequest 3d6ce850 peer,msg_id
F messages SavePreparedInlineMessageRequest f21f7f2f result,user_id,peer_types
F messages GetPreparedInlineMessageRequest 857ebdb8 bot,id
F messages SearchStickersRequest 29b1c66a q,emoticon,lang_code,offset,limit,hash,emojis
F messages ReportMessagesDeliveryRequest 5a6d7395 peer,id,push
F messages GetSavedDialogsByIDRequest 6f6f9c96 ids,parent_peer
F messages ReadSavedHistoryRequest ba4a3b5b parent_peer,peer,max_id
F messages ToggleTodoCompletedRequest d3e03124 peer,msg_id,completed,incompleted
F messages AppendTodoListRequest 21a61057 peer,msg_id,list
F messages ToggleSuggestedPostApprovalRequest 8107455c peer,msg_id,schedule_date,reject_comment,reject
F messages GetForumTopicsRequest 3ba47bff peer,offset_date,offset_id,offset_topic,limit,q
F messages GetForumTopicsByIDRequest af0a4a08 peer,topics
F messages EditForumTopicRequest cecc1134 peer,topic_id,title,icon_emoji_id,closed,hidden
F messages UpdatePinnedForumTopicRequest 175df251 peer,topic_id,pinned
F messages ReorderPinnedForumTopicsRequest e7841f0 peer,order,force
F messages CreateForumTopicRequest 2f98c3d5 peer,title,random_id,icon_color,icon_emoji_id,send_as,title_missing
F messages DeleteTopicHistoryRequest d2816f10 peer,top_msg_id
F messages GetEmojiGameInfoRequest fb7e8ca7 
F messages SummarizeTextRequest abbbd346 peer,id,to_lang,tone
F messages EditChatCreatorRequest f743b857 peer,user_id,password
F messages GetFutureChatCreatorAfterLeaveRequest 3b7d0ea6 peer
F messages EditChatParticipantRankRequest a00f32b0 peer,participant,rank
F messages DeclineUrlAuthRequest 35436bbc url
F messages CheckUrlAuthMatchCodeRequest c9a47b0b url,match_code
F messages ComposeMessageWithAIRequest daecc589 text,translate_to_lang,tone,proofread,emojify
F messages ReportReadMetricsRequest 4067c5e6 peer,metrics
F messages ReportMusicListenRequest ddbcd819 id,listened_duration
F messages AddPollAnswerRequest 19bc4b6d peer,msg_id,answer
F messages DeletePollAnswerRequest ac8505a5 peer,msg_id,option
F messages GetUnreadPollVotesRequest 43286cf2 peer,offset_id,add_offset,limit,max_id,min_id,top_msg_id
F messages ReadPollVotesRequest 1720b4d8 peer,top_msg_id
F messages SetBotGuestChatResultRequest b8f106e3 query_id,result
F messages DeleteParticipantReactionsRequest a0b80cf8 peer,participant
F messages DeleteParticipantReactionRequest e3b7f82c peer,msg_id,participant
F messages GetPersonalChannelHistoryRequest 55fb0996 user_id,limit,max_id,min_id,hash
F messages GetRichMessageRequest 501569cf peer,id
F messages TranslateRichMessageRequest 1a542004 to_lang,peer,id,text,tone
F messages ComposeRichMessageWithAIRequest 8d7ae6af text,translate_to_lang,tone,proofread,emojify
F messages RequestChatJoinWebViewRequest ba9ee679 query_id,platform,theme_params
F messages SetShareThemeRequest 698a9b1a peer,theme
F messages GetShareThemeBackdropsRequest f4599ef2 hash
F messages GetBotWidgetQueryAnswerRequest 5c550579 peer,msg_id,query_type,data
F messages SetBotWidgetQueryAnswerRequest f8cdec6a query_id,result
F messages EditMessageWidgetDataRequest f624bc1e peer,id,public_data,chat_data
F messages EditInlineBotMessageWidgetDataRequest 6396ce2b id,public_data,chat_data
F messages EditWidgetDataRequest eac343c0 widget_id,public_data,cache_time
F messages GetWidgetPublicDataRequest 6fc53181 peer,msg_id,hash
F messages TranscribeAudioFileRequest 72d2ef7 file
F messages GetTranscriptionLangsRequest ba6cd9aa peer
F updates GetStateRequest edd4882a 
F updates GetDifferenceRequest 19c2f763 pts,date,qts,pts_limit,pts_total_limit,qts_limit
F updates GetChannelDifferenceRequest 3173d78 channel,filter,pts,limit,force
F photos UpdateProfilePhotoRequest 9e82039 id,bot,fallback
F photos UploadProfilePhotoRequest 388a3b5 bot,file,video,video_start_ts,video_emoji_markup,fallback
F photos DeletePhotosRequest 87cf7f2f id
F photos GetUserPhotosRequest 91cd32a8 user_id,offset,max_id,limit
F photos UploadContactProfilePhotoRequest e14c4a71 user_id,file,video,video_start_ts,video_emoji_markup,suggest,save
F upload SaveFilePartRequest b304a621 file_id,file_part,bytes
F upload GetFileRequest be5335be location,offset,limit,precise,cdn_supported
F upload SaveBigFilePartRequest de7b673d file_id,file_part,file_total_parts,bytes
F upload GetWebFileRequest 24e6818d location,offset,limit
F upload GetCdnFileRequest 395f69da file_token,offset,limit
F upload ReuploadCdnFileRequest 9b2754a8 file_token,request_token
F upload GetCdnFileHashesRequest 91dc3f31 file_token,offset
F upload GetFileHashesRequest 9156982a location,offset
F help GetConfigRequest c4f9186b 
F help GetNearestDcRequest 1fb33026 
F help GetAppUpdateRequest 522d5a7d source
F help GetInviteTextRequest 4d392343 
F help GetSupportRequest 9cdf08cd 
F help SetBotUpdatesStatusRequest ec22cfcd pending_updates_count,message
F help GetCdnConfigRequest 52029342 
F help GetRecentMeUrlsRequest 3dc0f114 referer
F help GetTermsOfServiceUpdateRequest 2ca51fd1 
F help AcceptTermsOfServiceRequest ee72f79a id
F help GetDeepLinkInfoRequest 3fedc75f path
F help GetAppConfigRequest 61e3f854 hash
F help SaveAppLogRequest 6f02f748 events
F help GetPassportConfigRequest c661ad08 hash
F help GetSupportNameRequest d360e72c 
F help GetUserInfoRequest 38a08d3 user_id
F help EditUserInfoRequest 66b91b70 user_id,message,entities
F help GetPromoDataRequest c0977421 
F help HidePromoDataRequest 1e251c95 peer
F help DismissSuggestionRequest f50dbaa1 peer,suggestion
F help GetCountriesListRequest 735787a8 lang_code,hash
F help GetPremiumPromoRequest b81b93d4 
F help GetPeerColorsRequest da80f42f hash
F help GetPeerProfileColorsRequest abcfa9fd hash
F help GetTimezonesListRequest 49b30240 hash
F channels ReadHistoryRequest cc104937 channel,max_id
F channels DeleteMessagesRequest 84c1fd4e channel,id
F channels ReportSpamRequest f44a8315 channel,participant,id
F channels GetMessagesRequest ad8c9a23 channel,id
F channels GetParticipantsRequest 77ced9d0 channel,filter,offset,limit,hash
F channels GetParticipantRequest a0ab6cc6 channel,participant
F channels GetChannelsRequest a7f6bbb id
F channels GetFullChannelRequest 8736a09 channel
F channels CreateChannelRequest 91006707 title,about,geo_point,address,ttl_period,broadcast,megagroup,for_import,forum
F channels EditAdminRequest 9a98ad68 channel,user_id,admin_rights,rank
F channels EditTitleRequest 566decd0 channel,title
F channels EditPhotoRequest f12e57c9 channel,photo
F channels CheckUsernameRequest 10e6bd2c channel,username
F channels UpdateUsernameRequest 3514b3de channel,username
F channels JoinChannelRequest 7f6a1e22 channel
F channels LeaveChannelRequest f836aa95 channel
F channels InviteToChannelRequest c9e33d54 channel,users
F channels DeleteChannelRequest c0111fe3 channel
F channels ExportMessageLinkRequest e63fadeb channel,id,grouped,thread
F channels ToggleSignaturesRequest 418d549c channel,signatures_enabled,profiles_enabled
F channels GetAdminedPublicChannelsRequest f8b036af by_location,check_limit,for_personal,for_community_peer
F channels EditBannedRequest 96e6cd81 channel,participant,banned_rights
F channels GetAdminLogRequest 33ddf480 channel,q,max_id,min_id,limit,events_filter,admins
F channels SetStickersRequest ea8ca4f9 channel,stickerset
F channels ReadMessageContentsRequest eab5dc38 channel,id
F channels DeleteHistoryRequest 9baa9647 channel,max_id,for_everyone
F channels TogglePreHistoryHiddenRequest eabbb94c channel,enabled
F channels GetLeftChannelsRequest 8341ecc0 offset
F channels GetGroupsForDiscussionRequest f5dad378 
F channels SetDiscussionGroupRequest 40582bb2 broadcast,group
F channels EditLocationRequest 58e63f6d channel,geo_point,address
F channels ToggleSlowModeRequest edd49ef0 channel,seconds
F channels GetInactiveChannelsRequest 11e831ee 
F channels ConvertToGigagroupRequest b290c69 channel
F channels GetSendAsRequest e785a43f peer,for_paid_reactions,for_live_stories
F channels DeleteParticipantHistoryRequest 367544db channel,participant
F channels ToggleJoinToSendRequest e4cb9580 channel,enabled
F channels ToggleJoinRequestRequest ecc2618 channel,enabled,guard_bot,apply_to_invites
F channels ReorderUsernamesRequest b45ced1d channel,order
F channels ToggleUsernameRequest 50f24105 channel,username,active
F channels DeactivateAllUsernamesRequest a245dd3 channel
F channels ToggleForumRequest a2952b54 channel,enabled,tabs,sidebar
F channels ToggleAntiSpamRequest 68f3e4eb channel,enabled
F channels ReportAntiSpamFalsePositiveRequest a850a693 channel,msg_id
F channels ToggleParticipantsHiddenRequest 6a6e7854 channel,enabled
F channels UpdateColorRequest d8aa3671 channel,color,background_emoji_id,for_profile
F channels ToggleViewForumAsMessagesRequest 9738bb15 channel,enabled
F channels GetChannelRecommendationsRequest 25a71742 channel
F channels UpdateEmojiStatusRequest f0d3e6a8 channel,emoji_status
F channels SetBoostsToUnblockRestrictionsRequest ad399cee channel,boosts
F channels SetEmojiStickersRequest 3cd930b7 channel,stickerset
F channels RestrictSponsoredMessagesRequest 9ae91519 channel,restricted
F channels SearchPostsRequest f2c4f24d offset_rate,offset_peer,offset_id,limit,hashtag,query,allow_paid_stars
F channels UpdatePaidMessagesPriceRequest 4b12327b channel,send_paid_messages_stars,broadcast_messages_allowed
F channels ToggleAutotranslationRequest 167fc0a1 channel,enabled
F channels GetMessageAuthorRequest ece2a0e6 channel,id
F channels CheckSearchPostsFloodRequest 22567115 query
F channels SetMainProfileTabRequest 3583fcb1 channel,tab
F bots SendCustomRequestRequest aa2769ed custom_method,params
F bots AnswerWebhookJSONQueryRequest e6213f4d query_id,data
F bots SetBotCommandsRequest 517165a scope,lang_code,commands
F bots ResetBotCommandsRequest 3d8de0f9 scope,lang_code
F bots GetBotCommandsRequest e34c0dd6 scope,lang_code
F bots SetBotMenuButtonRequest 4504d54f user_id,button
F bots GetBotMenuButtonRequest 9c60eb28 user_id
F bots SetBotBroadcastDefaultAdminRightsRequest 788464e1 admin_rights
F bots SetBotGroupDefaultAdminRightsRequest 925ec9ea admin_rights
F bots SetBotInfoRequest 10cf3123 lang_code,bot,name,about,description
F bots GetBotInfoRequest dcd914fd lang_code,bot
F bots ReorderUsernamesRequest 9709b1c2 bot,order
F bots ToggleUsernameRequest 53ca973 bot,username,active
F bots CanSendMessageRequest 1359f4e6 bot
F bots AllowSendMessageRequest f132e3ef bot
F bots InvokeWebViewCustomMethodRequest 87fc5e7 bot,custom_method,params
F bots GetPopularAppBotsRequest c2510192 offset,limit
F bots AddPreviewMediaRequest 17aeb75a bot,lang_code,media
F bots EditPreviewMediaRequest 8525606f bot,lang_code,media,new_media
F bots DeletePreviewMediaRequest 2d0135b3 bot,lang_code,media
F bots ReorderPreviewMediasRequest b627f3aa bot,lang_code,order
F bots GetPreviewInfoRequest 423ab3ad bot,lang_code
F bots GetPreviewMediasRequest a2a5594d bot
F bots UpdateUserEmojiStatusRequest ed9f30c5 user_id,emoji_status
F bots ToggleUserEmojiStatusPermissionRequest 6de6392 bot,enabled
F bots CheckDownloadFileParamsRequest 50077589 bot,file_name,url
F bots GetAdminedBotsRequest b0711d83 
F bots UpdateStarRefProgramRequest 778b5ab3 bot,commission_permille,duration_months
F bots SetCustomVerificationRequest f4946757 peer,bot,custom_description,enabled
F bots GetBotRecommendationsRequest a1b70815 bot
F bots CheckUsernameRequest e3ac4c61 username,additional
F bots CreateBotRequest e5b17f2b name,username,manager_id,via_deeplink
F bots ExportBotTokenRequest bd0d99eb bot,revoke
F bots RequestWebViewButtonRequest 31a2a35e user_id,button
F bots GetRequestedWebViewButtonRequest bf25b7f3 bot,webapp_req_id
F bots GetAccessSettingsRequest 213853a3 bot
F bots EditAccessSettingsRequest 31813cd8 bot,add_users,restricted
F bots SetJoinChatResultsRequest e71a4810 query_id,result
F bots AddUsernameRequest 3501c08a bot,username
F bots RemoveUsernameRequest c704147d bot,username
F payments GetPaymentFormRequest 37148dbb invoice,theme_params
F payments GetPaymentReceiptRequest 2478d1cc peer,msg_id
F payments ValidateRequestedInfoRequest b6c8f12b invoice,info,save
F payments SendPaymentFormRequest 2d03522f form_id,invoice,credentials,requested_info_id,shipping_option_id,tip_amount
F payments GetSavedInfoRequest 227d824b 
F payments ClearSavedInfoRequest d83d70c1 credentials,info
F payments GetBankCardDataRequest 2e79d779 number
F payments ExportInvoiceRequest f91b065 invoice_media
F payments AssignAppStoreTransactionRequest 80ed747d receipt,purpose
F payments AssignPlayMarketTransactionRequest dffd50d3 receipt,purpose
F payments GetPremiumGiftCodeOptionsRequest 2757ba54 boost_peer
F payments CheckGiftCodeRequest 8e51b4c1 slug
F payments ApplyGiftCodeRequest f6e26854 slug
F payments GetGiveawayInfoRequest f4239425 peer,msg_id
F payments LaunchPrepaidGiveawayRequest 5ff58f20 peer,giveaway_id,purpose
F payments GetStarsTopupOptionsRequest c00ec7d3 
F payments GetStarsStatusRequest 4ea9b3bf peer,ton
F payments GetStarsTransactionsRequest 69da4557 peer,offset,limit,subscription_id,inbound,outbound,ascending,ton
F payments SendStarsFormRequest 7998c914 form_id,invoice
F payments RefundStarsChargeRequest 25ae8f4a user_id,charge_id
F payments GetStarsRevenueStatsRequest d91ffad6 peer,dark,ton
F payments GetStarsRevenueWithdrawalUrlRequest 2433dc92 peer,password,amount,ton
F payments GetStarsRevenueAdsAccountUrlRequest d1d7efc5 peer
F payments GetStarsTransactionsByIDRequest 2dca16b8 peer,id,ton
F payments GetStarsGiftOptionsRequest d3c96bc8 user_id
F payments GetStarsSubscriptionsRequest 32512c5 peer,offset,missing_balance
F payments ChangeStarsSubscriptionRequest c7770878 peer,subscription_id,canceled
F payments FulfillStarsSubscriptionRequest cc5bebb3 peer,subscription_id
F payments GetStarsGiveawayOptionsRequest bd1efd3e 
F payments GetStarGiftsRequest c4563590 hash
F payments SaveStarGiftRequest 2a2a697c stargift,unsave
F payments ConvertStarGiftRequest 74bf076b stargift
F payments BotCancelStarsSubscriptionRequest 6dfa0622 user_id,charge_id,restore
F payments GetConnectedStarRefBotsRequest 5869a553 peer,limit,offset_date,offset_link
F payments GetConnectedStarRefBotRequest b7d998f0 peer,bot
F payments GetSuggestedStarRefBotsRequest d6b48f7 peer,offset,limit,order_by_revenue,order_by_date
F payments ConnectStarRefBotRequest 7ed5348a peer,bot
F payments EditConnectedStarRefBotRequest e4fca4a3 peer,link,revoked
F payments GetStarGiftUpgradePreviewRequest 9c9abcb1 gift_id
F payments UpgradeStarGiftRequest aed6e4f5 stargift,keep_original_details
F payments TransferStarGiftRequest 7f18176a stargift,to_id
F payments GetUniqueStarGiftRequest a1974d72 slug
F payments GetSavedStarGiftsRequest a319e569 peer,offset,limit,collection_id,exclude_unsaved,exclude_saved,exclude_unlimited,exclude_unique,sort_by_value,exclude_upgradable,exclude_unupgradable,peer_color_available,exclude_hosted
F payments GetSavedStarGiftRequest b455a106 stargift
F payments GetStarGiftWithdrawalUrlRequest c8ca817b stargift,tmp_password
F payments ToggleChatStarGiftNotificationsRequest 60eaefa1 peer,enabled
F payments ToggleStarGiftsPinnedToTopRequest 1513e7b0 peer,stargift
F payments CanPurchaseStoreRequest 4fdc5ea7 purpose
F payments GetResaleStarGiftsRequest 7a5fa236 gift_id,offset,limit,attributes_hash,attributes,sort_by_price,sort_by_num,for_craft,stars_only
F payments UpdateStarGiftPriceRequest edbe6ccb stargift,resell_amount
F payments CreateStarGiftCollectionRequest 1f4a0e87 peer,title,stargift
F payments UpdateStarGiftCollectionRequest 4fddbee7 peer,collection_id,title,delete_stargift,add_stargift,order
F payments ReorderStarGiftCollectionsRequest c32af4cc peer,order
F payments DeleteStarGiftCollectionRequest ad5648e8 peer,collection_id
F payments GetStarGiftCollectionsRequest 981b91dd peer,hash
F payments GetUniqueStarGiftValueInfoRequest 4365af6b slug
F payments CheckCanSendGiftRequest c0c4edc9 gift_id
F payments GetStarGiftAuctionStateRequest 5c9ff4d6 auction,version
F payments GetStarGiftAuctionAcquiredGiftsRequest 6ba2cbec gift_id
F payments GetStarGiftActiveAuctionsRequest a5d0514d hash
F payments ResolveStarGiftOfferRequest e9ce781c offer_msg_id,decline
F payments SendStarGiftOfferRequest 8fb86b41 peer,slug,price,duration,random_id,allow_paid_stars
F payments GetStarGiftUpgradeAttributesRequest 6d038b58 gift_id
F payments GetCraftStarGiftsRequest fd05dd00 gift_id,offset,limit
F payments CraftStarGiftRequest b0f9684f stargift
F payments GetCurrencyRatesRequest d35983e8 
F payments GetOnrampProvidersRequest 3f3e00dc crypto_currency
F payments GetOnrampBaseCurrenciesRequest 1c8bedf3 provider,crypto_currency
F payments GetOnrampAvailabilityRequest 2ec29951 provider,crypto_currency,base_currency
F payments GetOnrampLimitsRequest 80e851fd provider,crypto_currency,base_currency,payment_method
F payments GetOnrampQuoteRequest e06645fa provider,crypto_currency,base_currency,base_amount,crypto_amount,payment_method
F payments CreateOnrampSessionRequest a2197cf6 provider,crypto_currency,address,payment_method,base_currency,base_amount,memo,theme,success_return_url,fail_return_url,crypto_amount
F payments WithdrawStarGiftRequest ec2030ae stargift,tmp_password,keep_on_profile
F payments DepositStarGiftRequest c0a2ea9f peer,slug,hide_sender
F payments DisplayStarGiftRequest 4aa5f0fe slug,peer
F payments DeleteStarGiftRequest 3cdaf8aa stargift
F stickers CreateStickerSetRequest 9021ab67 user_id,title,short_name,stickers,thumb,software,masks,emojis,text_color
F stickers RemoveStickerFromSetRequest f7760f51 sticker
F stickers ChangeStickerPositionRequest ffb6d4ca sticker,position
F stickers AddStickerToSetRequest 8653febe stickerset,sticker
F stickers SetStickerSetThumbRequest a76a5392 stickerset,thumb,thumb_document_id
F stickers CheckShortNameRequest 284b3639 short_name
F stickers SuggestShortNameRequest 4dafc503 title
F stickers ChangeStickerRequest f5537ebc sticker,emoji,mask_coords,keywords
F stickers RenameStickerSetRequest 124b1c00 stickerset,title
F stickers DeleteStickerSetRequest 87704394 stickerset
F stickers ReplaceStickerRequest 4696459a sticker,new_sticker
F phone GetCallConfigRequest 55451fa9 
F phone RequestCallRequest 42ff96ed user_id,random_id,g_a_hash,protocol,video
F phone AcceptCallRequest 3bd2b4a0 peer,g_b,protocol
F phone ConfirmCallRequest 2efe1722 peer,g_a,key_fingerprint,protocol
F phone ReceivedCallRequest 17d54f61 peer
F phone DiscardCallRequest b2cbc1c0 peer,duration,reason,connection_id,video
F phone SetCallRatingRequest 59ead627 peer,rating,comment,user_initiative
F phone SaveCallDebugRequest 277add7e peer,debug
F phone SendSignalingDataRequest ff7a9383 peer,data
F phone CreateGroupCallRequest 48cdc6d8 peer,random_id,title,schedule_date,rtmp_stream
F phone JoinGroupCallRequest 8fb53057 call,join_as,params,invite_hash,public_key,block,muted,video_stopped
F phone LeaveGroupCallRequest 500377f9 call,source
F phone InviteToGroupCallRequest 7b393160 call,users
F phone DiscardGroupCallRequest 7a777135 call
F phone ToggleGroupCallSettingsRequest 974392f2 call,join_muted,messages_enabled,send_paid_messages_stars,reset_invite_hash
F phone GetGroupCallRequest 41845db call,limit
F phone GetGroupParticipantsRequest c558d8ab call,ids,sources,offset,limit
F phone CheckGroupCallRequest b59cf977 call,sources
F phone ToggleGroupCallRecordRequest f128c708 call,title,video_portrait,start,video
F phone EditGroupCallParticipantRequest a5273abf call,participant,muted,volume,raise_hand,video_stopped,video_paused,presentation_paused
F phone EditGroupCallTitleRequest 1ca6ac0a call,title
F phone GetGroupCallJoinAsRequest ef7c213a peer
F phone ExportGroupCallInviteRequest e6aa647f call,can_self_unmute
F phone ToggleGroupCallStartSubscriptionRequest 219c34e6 call,subscribed
F phone StartScheduledGroupCallRequest 5680e342 call
F phone SaveDefaultGroupCallJoinAsRequest 575e1f8c peer,join_as
F phone JoinGroupCallPresentationRequest cbea6bc4 call,params
F phone LeaveGroupCallPresentationRequest 1c50d144 call
F phone GetGroupCallStreamChannelsRequest 1ab21940 call
F phone GetGroupCallStreamRtmpUrlRequest 5af4c73a peer,revoke,live_story
F phone SaveCallLogRequest 41248786 peer,file
F phone CreateConferenceCallRequest 7d0444bb random_id,public_key,block,params,muted,video_stopped,join
F phone DeleteConferenceCallParticipantsRequest 8ca60525 call,ids,block,only_left,kick
F phone SendConferenceCallBroadcastRequest c6701900 call,block
F phone InviteConferenceCallParticipantRequest bcf22685 call,user_id,video
F phone DeclineConferenceCallInviteRequest 3c479971 msg_id
F phone GetGroupCallChainBlocksRequest ee9f88a6 call,sub_chain_id,offset,limit
F phone SendGroupCallMessageRequest b1d11410 call,random_id,message,allow_paid_stars,send_as
F phone SendGroupCallEncryptedMessageRequest e5afa56d call,encrypted_message
F phone DeleteGroupCallMessagesRequest f64f54f7 call,messages,report_spam
F phone DeleteGroupCallParticipantMessagesRequest 1dbfeca0 call,participant,report_spam
F phone GetGroupCallStarsRequest 6f636302 call
F phone SaveDefaultSendAsRequest 4167add1 call,send_as
F langpack GetLangPackRequest f2f2330a lang_pack,lang_code
F langpack GetStringsRequest efea3803 lang_pack,lang_code,keys
F langpack GetDifferenceRequest cd984aa5 lang_pack,lang_code,from_version
F langpack GetLanguagesRequest 42c6978f lang_pack
F langpack GetLanguageRequest 6a596502 lang_pack,lang_code
F folders EditPeerFoldersRequest 6847d0ab folder_peers
F stats GetBroadcastStatsRequest ab42441a channel,dark
F stats LoadAsyncGraphRequest 621d5fa0 token,x
F stats GetMegagroupStatsRequest dcdf8607 channel,dark
F stats GetMessagePublicForwardsRequest 5f150144 channel,msg_id,offset,limit
F stats GetMessageStatsRequest b6e0a3f5 channel,msg_id,dark
F stats GetStoryStatsRequest 374fef40 peer,id,dark
F stats GetStoryPublicForwardsRequest a6437ef6 peer,id,offset,limit
F stats GetPollStatsRequest c27dfa68 peer,msg_id,dark
F chatlists ExportChatlistInviteRequest 8472478e chatlist,title,peers
F chatlists DeleteExportedInviteRequest 719c5c5e chatlist,slug
F chatlists EditExportedInviteRequest 653db63d chatlist,slug,title,peers
F chatlists GetExportedInvitesRequest ce03da83 chatlist
F chatlists CheckChatlistInviteRequest 41c10fff slug
F chatlists JoinChatlistInviteRequest a6b1e39a slug,peers
F chatlists GetChatlistUpdatesRequest 89419521 chatlist
F chatlists JoinChatlistUpdatesRequest e089f8f5 chatlist,peers
F chatlists HideChatlistUpdatesRequest 66e486fb chatlist
F chatlists GetLeaveChatlistSuggestionsRequest fdbcd714 chatlist
F chatlists LeaveChatlistRequest 74fae13a chatlist,peers
F stories CanSendStoryRequest 30eb63f0 peer
F stories SendStoryRequest 8f9e6898 peer,media,privacy_rules,random_id,media_areas,caption,entities,period,fwd_from_id,fwd_from_story,albums,music,pinned,noforwards,fwd_modified
F stories EditStoryRequest 2c63a72b peer,id,media,media_areas,caption,entities,privacy_rules,music
F stories DeleteStoriesRequest ae59db5f peer,id
F stories TogglePinnedRequest 9a75a1ef peer,id,pinned
F stories GetAllStoriesRequest eeb0d625 state,next,hidden
F stories GetPinnedStoriesRequest 5821a5dc peer,offset_id,limit
F stories GetStoriesArchiveRequest b4352016 peer,offset_id,limit
F stories GetStoriesByIDRequest 5774ca74 peer,id
F stories ToggleAllStoriesHiddenRequest 7c2557c4 hidden
F stories ReadStoriesRequest a556dac8 peer,max_id
F stories IncrementStoryViewsRequest b2028afb peer,id
F stories GetStoryViewsListRequest 7ed23c57 peer,id,offset,limit,q,just_contacts,reactions_first,forwards_first
F stories GetStoriesViewsRequest 28e16cc8 peer,id
F stories ExportStoryLinkRequest 7b8def20 peer,id
F stories ReportRequest 19d8eb45 peer,id,option,message
F stories ActivateStealthModeRequest 57bbd166 past,future
F stories SendReactionRequest 7fd736b2 peer,story_id,reaction,add_to_recent
F stories GetPeerStoriesRequest 2c4ada50 peer
F stories GetAllReadPeerStoriesRequest 9b5ae7f9 
F stories GetPeerMaxIDsRequest 78499170 id
F stories GetChatsToSendRequest a56a8b60 
F stories TogglePeerStoriesHiddenRequest bd0415c4 peer,hidden
F stories GetStoryReactionsListRequest b9b2881f peer,id,limit,reaction,offset,forwards_first
F stories TogglePinnedToTopRequest b297e9b peer,id
F stories SearchPostsRequest d1810907 offset,limit,hashtag,area,peer
F stories CreateAlbumRequest a36396e5 peer,title,stories
F stories UpdateAlbumRequest 5e5259b6 peer,album_id,title,delete_stories,add_stories,order
F stories ReorderAlbumsRequest 8535fbd9 peer,order
F stories DeleteAlbumRequest 8d3456d0 peer,album_id
F stories GetAlbumsRequest 25b3eac7 peer,hash
F stories GetAlbumStoriesRequest ac806d61 peer,album_id,offset,limit
F stories StartLiveRequest d069ccde peer,privacy_rules,random_id,caption,entities,messages_enabled,send_paid_messages_stars,pinned,noforwards,rtmp_stream
F premium GetBoostsListRequest 60f67660 peer,offset,limit,gifts
F premium GetMyBoostsRequest be77b4a 
F premium ApplyBoostRequest 6b7da746 peer,slots
F premium GetBoostsStatusRequest 42f1f61 peer
F premium GetUserBoostsRequest 39854d1f peer,user_id
F smsjobs IsEligibleToJoinRequest edc39d0 
F smsjobs JoinRequest a74ece2d 
F smsjobs LeaveRequest 9898ad73 
F smsjobs UpdateSettingsRequest 93fa0bf allow_international
F smsjobs GetStatusRequest 10a698e8 
F smsjobs GetSmsJobRequest 778d902f job_id
F smsjobs FinishJobRequest 4f1ebf24 job_id,error
F fragment GetCollectibleInfoRequest be1e85ba collectible
F aicompose CreateToneRequest 4aa83913 emoji_id,title,prompt,display_author
F aicompose UpdateToneRequest 903bcf59 tone,display_author,emoji_id,title,prompt
F aicompose SaveToneRequest 1782cbb1 tone,unsave
F aicompose DeleteToneRequest dd39316a tone
F aicompose GetToneRequest b2e8ba03 tone
F aicompose GetTonesRequest abd59201 hash
F aicompose GetToneExampleRequest d1b4ab14 tone,num
F communities CreateRequest a63859ec title,peer,about,hidden
F communities TogglePeerLinkRequest 736dcfea community,peer,visible,hidden,deleted
F communities GetJoinedCommunitiesRequest a663e830 
F communities ToggleCommunityCollapsedInDialogsRequest d766e3ea community,collapsed
F communities GetPeerLinkRequestsRequest 93773344 community,offset,limit
F communities TogglePeerLinkRequestApprovalRequest 8c8219a8 community,peer,reject
F communities ToggleAllPeerLinkRequestApprovalRequest bfe3dd3d community,reject
F communities ToggleParticipantBannedRequest 9967ad0f community,participant,unban
F communities GetParticipantJoinedChatsRequest f87eabab community,participant
F ephemeral SendMessageRequest ba8d5f35 receiver_id,message,random_id,peer,query_id,entities,media,reply_markup,rich_message,reply_to,invert_media,welcome,anchor,noforwards
F ephemeral DeleteMessageRequest 92f6e797 receiver_id,id,peer
F ephemeral ReportMessageRequest 8704f2bf peer,id,option,message
F ephemeral GetCallbackAnswerRequest 3fa464c8 peer,id,data
F ephemeral EditMessageRequest cf9c725b receiver_id,id,peer,message,media,entities,reply_markup,rich_message,invert_media,welcome
F ephemeral DeleteWelcomeMessageRequest e882a9e1 peer,id
F ephemeral DeleteAllWelcomeMessagesRequest 734f9721 peer
F ephemeral GetWelcomeMessagesRequest db9ac18d peer,hash
F toncenter PerformApiRequestRequest 8d7bdd61 endpoint,query,payload,post
F toncenter GetStreamingUrlRequest cdaf63c7 
F wallet GetStateRequest ab83b33a 
F wallet GetUserAddressesRequest 5275dfdd id,addresses,force
F wallet GetTransactionsRequest a8830a83 offset,limit,inbound,outbound
F wallet GetTransactionsByIDsRequest 811ceab6 id
F wallet GetTransactionsByMsgHashRequest a6bb795d msg_hash
F wallet ExportSecretPhraseRequest 9077c9ac password
F wallet FetchEncryptedSecretPhrasePartRequest f53925cf token,public_key
F wallet ReplaceWalletRequest d8c72eec wallet,password
F wallet DisableBackupRequest b0bf0da password,new_public_key,proof
F wallet GetBackupHolderDcsRequest d179d494 
F wallet EnableBackupRequest 4500c525 parts,new_public_key,proof
F wallet GetProofChallengeRequest 2025e697 
F wallet SendTransferRequest d9e5d9e2 data_normal,user_id,random_id,data_gasless
F wallet GetGaslessInfoRequest 742df0a1 
F wallet GetExistingWaltBalanceRequest 691f4360 
F wallet GetNftsRequest 8c12f3a4 offset,limit
F wallet TonConnectCreateSessionRequest cc931046 dapp_client_id,manifest_url
F wallet TonConnectRegisterKeyRequest 338bcf1c session_id,client_id
F wallet TonConnectSubmitConnectResultRequest c2c00779 session_id,challenge_answer,body,trace_id,error
F wallet TonConnectGetPendingRequest 11aee065 dapp_client_id,session_id
F wallet TonConnectClaimRequestRequest 66b57b41 session_id,msg_id,app_request_id,challenge_answer,declined
F wallet TonConnectSubmitResponseRequest fac67d3c session_id,msg_id,body,trace_id
F wallet TonConnectNextEventIdRequest 775d7244 session_id
F wallet TonConnectCloseSessionRequest d63f61ce session_id,body
F wallet TonConnectGetSessionsRequest a7ffb56e 
F wallet SetCardStickersRequest 68509ac stickers,bg_nft_address
"""
