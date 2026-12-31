# TL constructor registry data generated from grammers-tl-types
# 0.12 tl/api.tl (TL layer 233): name, constructor id, fields in
# Telethon __init__ order (required, optional, flag booleans).
TL_REGISTRY_NAMESPACED = """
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
N auth SentCode 5e002502 type,phone_code_hash,next_type,timeout
N auth SentCodeSuccess 2390fe44 authorization
N auth SentCodePaymentRequired f8827ebf store_product,phone_code_hash,support_email_address,support_email_subject,premium_days,currency,amount
N auth Authorization 2ea2c0d4 user,otherwise_relogin_days,tmp_sessions,future_auth_token,setup_password_required
N auth AuthorizationSignUpRequired 44747e9a terms_of_service
N auth ExportedAuthorization b434e2b8 id,bytes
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
N updates State a56c2a3e pts,qts,date,seq,unread_count
N updates DifferenceEmpty 5d75a138 date,seq
N updates Difference f49ca0 new_messages,new_encrypted_messages,other_updates,chats,users,state
N updates DifferenceSlice a8fb1981 new_messages,new_encrypted_messages,other_updates,chats,users,intermediate_state
N updates DifferenceTooLong 4afe8f6d pts
N photos Photos 8dca6aa5 photos,users
N photos PhotosSlice 15051f54 count,photos,users
N photos Photo 20212ca8 photo,users
N upload File 96a18d5 type,mtime,bytes
N upload FileCdnRedirect f18cda44 dc_id,file_token,encryption_key,encryption_iv,file_hashes
N help AppUpdate ccbbce30 id,version,text,entities,document,url,sticker,can_not_skip
N help NoAppUpdate c45a6536 
N help InviteText 18cb9f78 message
N messages DhConfigNotModified c0e24635 random
N messages DhConfig 2c221edd g,p,version,random
N messages SentEncryptedMessage 560f8935 date
N messages SentEncryptedFile 9493ff32 date,file
N help Support 17c6b5f6 phone_number,user
N contacts Found b3134d9d my_results,results,chats,users
N account PrivacyRules 50a04e45 rules,chats,users
N messages StickersNotModified f1749a22 
N messages Stickers 30a6ec7e hash,stickers
N messages AllStickersNotModified e86602c3 
N messages AllStickers cdbbcebb hash,sets
N messages AffectedMessages 84d19185 pts,pts_count
N account Authorizations 4bff8ea0 authorization_ttl_days,authorizations
N account Password 957b50fb new_algo,new_secure_algo,secure_random,current_algo,srp_B,srp_id,hint,email_unconfirmed_pattern,pending_reset_date,login_email_pattern,has_recovery,has_secure_values,has_password
N account PasswordSettings 9a5c33e5 email,secure_settings
N account PasswordInputSettings c23727c9 new_algo,new_password_hash,hint,email,new_secure_settings
N auth PasswordRecovery 137948a5 email_pattern
N messages StickerSet 6e153f16 set,packs,keywords,documents
N messages StickerSetNotModified d3f924eb 
N contacts ResolvedPeer 7f077ad9 peer,chats,users
N updates ChannelDifferenceEmpty 3e11affb pts,timeout,final
N updates ChannelDifferenceTooLong a4bcc6fe dialog,messages,chats,users,timeout,final
N updates ChannelDifference 2064674e pts,new_messages,other_updates,chats,users,timeout,final
N channels ChannelParticipants 9ab0feaf count,participants,chats,users
N channels ChannelParticipantsNotModified f0173fe9 
N channels ChannelParticipant dfb80317 participant,chats,users
N help TermsOfService 780a0310 id,text,entities,min_age_confirm,popup
N messages SavedGifsNotModified e8025ca2 
N messages SavedGifs 84a02a0d hash,gifs
N messages BotResults e021f2f6 query_id,results,cache_time,users,next_offset,switch_pm,switch_webview,gallery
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
N messages PeerDialogs 3371c354 dialogs,messages,chats,users,state
N contacts TopPeersNotModified de266ef5 
N contacts TopPeers 70b772a8 categories,chats,users
N contacts TopPeersDisabled b52c939d 
N messages FeaturedStickersNotModified c6dc0c66 count
N messages FeaturedStickers be382906 hash,count,sets,unread,premium
N messages RecentStickersNotModified b17f890 
N messages RecentStickers 88d37c56 hash,packs,stickers,dates
N messages ArchivedStickers 4fcba9c8 count,sets
N messages StickerSetInstallResultSuccess 38641628 
N messages StickerSetInstallResultArchive 35e410a8 sets
N messages HighScores 9a3bfd99 scores,users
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
N account TmpPassword db64fd34 tmp_password,valid_until
N phone PhoneCall ec82e140 phone_call,users
N upload CdnFileReuploadNeeded eea8e46e request_token
N upload CdnFile a99fca4f bytes
N channels AdminLogResults ed8af74d events,chats,users
N messages FavedStickersNotModified 9e8fa6d3 
N messages FavedStickers 2cb51097 hash,packs,stickers
N help RecentMeUrls e0310d7 urls,chats,users
N account WebAuthorizations ed56c9fc authorizations,users
N messages FoundStickerSetsNotModified d54b65d 
N messages FoundStickerSets 8af09dd2 hash,sets
N help TermsOfServiceUpdateEmpty e3309f7f expires
N help TermsOfServiceUpdate 28ecf961 expires,terms_of_service
N account AuthorizationForm ad2e1cd8 required_types,values,errors,users,privacy_policy_url
N account SentEmailCode 811f854f email_pattern,length
N help DeepLinkInfoEmpty 66afa166 
N help DeepLinkInfo 6a4ee832 message,entities,update_app
N account Takeout 4dba4501 id
N help PassportConfigNotModified bfb9f457 
N help PassportConfig a098d6af hash,countries_langs
N help SupportName 8c05f1c9 name
N help UserInfoEmpty f3ae2eed 
N help UserInfo 1eb3758 message,entities,author,date
N account WallPapersNotModified 1c199183 
N account WallPapers cdc3858c hash,wallpapers
N account AutoDownloadSettings 63cacf26 low,medium,high
N messages SearchCounter e844ebff filter,count,inexact
N account ThemesNotModified f41eb622 
N account Themes 9a3d8c6d hash,themes
N auth LoginToken 629f1980 expires,token
N auth LoginTokenMigrateTo 68e9916 dc_id,token
N auth LoginTokenSuccess 390d5c5e authorization
N account ContentSettings 57e28221 sensitive_enabled,sensitive_can_change
N messages InactiveChats a927fec5 dates,chats,users
N messages VotesList 4899484e count,votes,chats,users,next_offset
N payments BankCardData 3e24e573 title,open_urls
N stats BroadcastStats 396ca5fc period,followers,views_per_post,shares_per_post,reactions_per_post,views_per_story,shares_per_story,reactions_per_story,enabled_notifications,growth_graph,followers_graph,mute_graph,top_hours_graph,interactions_graph,iv_interactions_graph,views_by_source_graph,new_followers_by_source_graph,languages_graph,reactions_by_emotion_graph,story_interactions_graph,story_reactions_by_emotion_graph,recent_posts_interactions
N help PromoDataEmpty 98f6ac75 expires
N help PromoData 8a4d87a expires,pending_suggestions,dismissed_suggestions,chats,users,peer,psa_type,psa_message,custom_pending_suggestion,proxy
N stats MegagroupStats ef7ff916 period,members,messages,viewers,posters,growth_graph,members_graph,new_members_by_source_graph,languages_graph,messages_graph,actions_graph,top_hours_graph,weekdays_graph,top_posters,top_admins,top_inviters,users
N help CountryCode 4203c5ef country_code,prefixes,patterns
N help Country c3878e23 iso2,default_name,country_codes,name,hidden
N help CountriesListNotModified 93cc1f32 
N help CountriesList 87d0759e countries,hash
N messages MessageViews b6c4f543 views,chats,users
N messages DiscussionMessage a6341782 messages,unread_count,chats,users,max_id,read_inbox_max_id,read_outbox_max_id
N stats MessageStats 7fe91c14 views_graph,reactions_by_emotion_graph
N phone GroupCall 9e727aad call,participants,participants_next_offset,chats,users
N phone GroupParticipants f47751b6 count,participants,next_offset,chats,users,version
N messages HistoryImport 1662af0b id
N messages HistoryImportParsed 5e0fb7b9 title,pm,group
N messages AffectedFoundMessages ef8d3e6c pts,pts_count,offset,messages
N messages ExportedChatInvites bdc62dcc count,invites,users
N messages ExportedChatInvite 1871be50 invite,users
N messages ExportedChatInviteReplaced 222600ef invite,new_invite,users
N messages ChatInviteImporters 81b6b00a count,importers,users
N messages ChatAdminsWithInvites b69b72d7 admins,users
N messages CheckedHistoryImportPeer a24de717 confirm_text
N phone JoinAsPeers afe5623f peers,chats,users
N phone ExportedGroupCallInvite 204bd158 link
N stickers SuggestedShortName 85fea03f short_name
N account ResetPasswordFailedWait e3779861 retry_date
N account ResetPasswordRequestedWait e9effc7d until_date
N account ResetPasswordOk e926d63e 
N account ChatThemesNotModified e011e1c4 
N account ChatThemes be098173 hash,themes,chats,users,next_offset
N messages SponsoredMessages ffda656d messages,chats,users,posts_between,start_delay,between_delay
N messages SponsoredMessagesEmpty 1839490f 
N messages SearchResultsCalendar 147ee23c count,min_date,min_msg_id,periods,messages,chats,users,offset_id_offset,inexact
N messages SearchResultsPositions 53b22baf count,positions
N channels SendAsPeers f496b0c6 peers,chats,users
N users UserFull 3b6d152e full_user,chats,users
N messages PeerSettings 6880b94d settings,chats,users
N auth LoggedOut c3a2835f future_auth_token
N messages MessageReactionsList 31bd492d count,reactions,chats,users,next_offset
N messages AvailableReactionsNotModified 9f071957 
N messages AvailableReactions 768e3aad hash,reactions
N phone GroupCallStreamChannels d0e482b2 channels
N phone GroupCallStreamRtmpUrl 2dbf3432 url,key
N account SavedRingtonesNotModified fbf6e8b1 
N account SavedRingtones c1e92cc5 hash,ringtones
N account SavedRingtone b7263f6d 
N account SavedRingtoneConverted 1f307eb7 document
N payments ExportedInvoice aed0cbd9 url
N messages TranscribedAudio cfb9d957 transcription_id,text,trial_remains_num,trial_remains_until_date,pending
N help PremiumPromo 5334759c status_text,status_entities,video_sections,videos,period_options,users
N account EmojiStatusesNotModified d08ce645 
N account EmojiStatuses 90c467d1 hash,statuses
N messages ReactionsNotModified b06fdbdf 
N messages Reactions eafdf716 hash,reactions
N account EmailVerified 2b96cd1b email
N account EmailVerifiedLogin e1bb0d61 email,sent_code
N messages ForumTopics 367617d3 count,topics,messages,chats,users,pts,order_by_create_date
N messages EmojiGroupsNotModified 6fb4ad87 
N messages EmojiGroups 881fb94b hash,groups
N messages TranslateResult 33db32f8 result
N account AutoSaveSettings 4c3e069d users_settings,chats_settings,broadcasts_settings,exceptions,chats,users
N help AppConfigNotModified 7cde641d 
N help AppConfig dd18782e hash,config
N messages BotApp eb50adf5 app,inactive,request_write_access,has_settings
N chatlists ExportedChatlistInvite 10e6e3a6 filter,invite
N chatlists ExportedInvites 10ab6dc7 invites,chats,users
N chatlists ChatlistInviteAlready fa87f659 filter_id,missing_peers,already_peers,chats,users
N chatlists ChatlistInvite f10ece2f title,peers,chats,users,emoticon,title_noanimate
N chatlists ChatlistUpdates 93bd878d missing_peers,chats,users
N bots BotInfo e8a775b0 name,about,description
N stories AllStoriesNotModified 1158fe3e state,stealth_mode
N stories AllStories 6efc5e81 count,state,peer_stories,chats,users,stealth_mode,has_more
N stories Stories 63c3dd0a count,stories,chats,users,pinned_to_top
N stories StoryViewsList 59d78fc5 count,views_count,forwards_count,reactions_count,views,chats,users,next_offset
N stories StoryViews de9eed1d views,users
N stories PeerStories cae68768 stories,chats,users
N messages WebPage fd5e12bd webpage,chats,users
N payments CheckedGiftCode eb983f8f date,days,chats,users,from_id,giveaway_msg_id,to_id,used_date,via_giveaway
N payments GiveawayInfo 4367daa0 start_date,joined_too_early_date,admin_disallowed_chat_id,disallowed_country,participating,preparing_results
N payments GiveawayInfoResults e175e66f start_date,finish_date,winners_count,gift_code_slug,stars_prize,activated_count,winner,refunded
N premium BoostsList 86f8613c count,boosts,users,next_offset
N premium MyBoosts 9ae228e2 my_boosts,chats,users
N premium BoostsStatus 4959427a level,current_level_boosts,boosts,boost_url,gift_boosts,next_level_boosts,premium_audience,prepaid_giveaways,my_boost_slots,my_boost
N stats StoryStats 50cd067c views_graph,reactions_by_emotion_graph
N stats PublicForwards 93037e20 count,forwards,chats,users,next_offset
N help PeerColorSet 26219a58 colors
N help PeerColorProfileSet 767d61eb palette_colors,bg_colors,story_colors
N help PeerColorOption adec6ebe color_id,colors,dark_colors,channel_min_level,group_min_level,hidden
N help PeerColorsNotModified 2ba1f5ce 
N help PeerColors f8ed08 hash,colors
N stories StoryReactionsList aa5f789c count,reactions,chats,users,next_offset
N messages SavedDialogs f83ae221 dialogs,messages,chats,users
N messages SavedDialogsSlice 44ba9dd9 count,dialogs,messages,chats,users
N messages SavedDialogsNotModified c01f6fe8 count
N messages SavedReactionTagsNotModified 889b59ef 
N messages SavedReactionTags 3259950a tags,hash
N smsjobs EligibleToJoin dc8b44cf terms_url,monthly_sent_sms
N smsjobs Status 2aee9191 recent_sent,recent_since,recent_remains,total_sent,total_since,terms_url,last_gift_slug,allow_international
N help TimezonesListNotModified 970708cc 
N help TimezonesList 7b74ed71 timezones,hash
N messages QuickReplies c68d6695 quick_replies,messages,chats,users
N messages QuickRepliesNotModified 5f91eb5b 
N account ConnectedBots 17d7f87b connected_bots,users
N messages DialogFilters 2ad93719 filters,tags_enabled
N messages MyStickers faff629d count,sets
N fragment CollectibleInfo 6ebdff91 purchase_date,currency,amount,crypto_currency,crypto_amount,url
N contacts ContactBirthdays 114ff30d contacts,users
N messages InvitedUsers 7f5defa6 updates,missing_invitees
N account BusinessChatLinks ec43a2d1 links,chats,users
N account ResolvedBusinessChatLinks 9a23af21 peer,message,chats,users,entities
N channels SponsoredMessageReportResultChooseOption 846f9e42 title,options
N channels SponsoredMessageReportResultAdsHidden 3e3bcf2f 
N channels SponsoredMessageReportResultReported ad798849 
N messages AvailableEffectsNotModified d1ed9a5b 
N messages AvailableEffects bddb616e hash,effects,documents
N payments StarsStatus 6c9ce8ed balance,chats,users,subscriptions,subscriptions_next_offset,subscriptions_missing_balance,history,next_offset
N stories FoundStories e2de7737 count,stories,chats,users,next_offset
N payments StarsRevenueStats 6c207376 revenue_graph,status,usd_rate,top_hours_graph
N payments StarsRevenueWithdrawalUrl 1dab80b7 url
N payments StarsRevenueAdsAccountUrl 394e7f21 url
N bots PopularAppBots 1991b13b users,next_offset
N bots PreviewInfo ca71d64 media,lang_codes
N payments StarGiftsNotModified a388a368 
N payments StarGifts 2ed82995 hash,gifts,chats,users
N messages BotPreparedInlineMessage 8ecf0511 id,expire_date
N messages PreparedInlineMessage ff57708d query_id,result,peer_types,cache_time,users
N payments ConnectedStarRefBots 98d5ea1d count,connected_bots,users
N payments SuggestedStarRefBots b4d5d859 count,suggested_bots,users,next_offset
N messages FoundStickersNotModified 6010c534 next_offset
N messages FoundStickers 82c9e290 hash,stickers,next_offset
N payments StarGiftUpgradePreview 3de1dfed sample_attributes,prices,next_prices
N users Users 62d706b8 users
N users UsersSlice 315a4974 count,users
N payments UniqueStarGift 416c56e8 gift,chats,users
N messages WebPagePreview 8c9a88ac media,chats,users
N payments SavedStarGifts 95f389b1 count,gifts,chats,users,chat_notifications_enabled,next_offset
N payments StarGiftWithdrawalUrl 84aa3a9c url
N account PaidMessagesRevenue 1e109708 stars_amount
N contacts SponsoredPeersEmpty ea32b4b1 
N contacts SponsoredPeers eb032884 peers,chats,users
N payments ResaleStarGifts 947a12df count,gifts,chats,users,next_offset,attributes,attributes_hash,counters
N stories CanSendStoryCount c387c04e count_remains
N payments StarGiftCollectionsNotModified a0ba4f17 
N payments StarGiftCollections 8a2932f3 collections
N stories AlbumsNotModified 564edaeb 
N stories Albums c3987a3a hash,albums
N payments UniqueStarGiftValueInfo 512fe446 currency,value,initial_sale_date,initial_sale_stars,initial_sale_price,last_sale_date,last_sale_price,floor_price,average_price,listed_count,fragment_listed_count,fragment_listed_url,last_sale_on_fragment,value_is_average
N users SavedMusicNotModified e3878aa4 count
N users SavedMusic 34a2f297 count,documents
N account SavedMusicIdsNotModified 4fc81d6e 
N account SavedMusicIds 998d6636 ids
N payments CheckCanSendGiftResultOk 374fa7ad 
N payments CheckCanSendGiftResultFail d5e58274 reason
N phone GroupCallStars 9d1dbd26 total_stars,top_donors,chats,users
N payments StarGiftAuctionState 6b39f4ec gift,state,user_state,timeout,users,chats
N payments StarGiftAuctionAcquiredGifts 7d5bd1f0 gifts,users,chats
N payments StarGiftActiveAuctionsNotModified db33dad0 
N payments StarGiftActiveAuctions aef6abbc auctions,users,chats
N account Passkeys f8e0aa1c passkeys
N account PasskeyRegistrationOptions e16b5ce1 options
N auth PasskeyLoginOptions e2037789 options
N payments StarGiftUpgradeAttributes 46c6e36f attributes
N messages EmojiGameOutcome da2ad647 seed,stake_ton_amount,ton_amount
N messages EmojiGameUnavailable 59e65335 
N messages EmojiGameDiceInfo 44e56023 game_hash,prev_stake,current_streak,params,plays_left
N bots ExportedBotToken 3c60b621 token
N bots RequestedButton f13bbcd7 webapp_req_id
N messages ComposedMessageWithAI 90d7adfa result_text,diff_text
N stats PollStats 2999beed votes_graph
N aicompose TonesNotModified c1f46103 
N aicompose Tones 6c9d0efe hash,tones,users
N bots AccessSettings dd1fbf93 add_users,restricted
N messages ChatInviteJoinResultOk 445663a7 updates
N messages ChatInviteJoinResultWebView 61ca29d3 bot_id,query_id,users
N account WebBrowserSettingsNotModified c31c8f4e 
N account WebBrowserSettings 79eb8cb3 external_exceptions,inapp_exceptions,hash,open_external_browser,display_close_button
N communities PeerLinkRequests 2244afad total_count,requests,chats,users,next_offset
N communities ParticipantJoinedChats 8d78512a creator_chat_ids,joined_chat_ids,chats,users
N messages TranslatedRichMessage 4203998f result
N messages ComposedRichMessageWithAI 4c4537c8 result
N ephemeral WelcomeMessagesNotModified 59ffdb31 
N ephemeral WelcomeMessages 104fc872 hash,messages
N payments CurrencyRates bbcce4c2 rates
N toncenter ApiResponse ac8dfe19 response
N toncenter StreamingUrl 19887601 url,expires
N wallet UserAddresses 928e7b55 addresses,users
N wallet Transactions 4322d5a5 balance,transactions,chats,users,next_offset
N wallet SecretPhraseParts e6d0ef01 token,dcs
N wallet EncryptedSecretPhrasePart 18e82537 data
N wallet HolderDc f9d612ef dc,public_key
N wallet ProofChallenge 99e41707 payload,expires,domain
N wallet TonConnectChallenge 4bc89693 challenge,event_id
N wallet TonConnectPending 85c0f124 session,requests
N wallet TonConnectSessions e1f6896 sessions
N wallet ExistingBalance bde90a8d url,has_balance
N wallet NftAttribute 4c1ef10e trait_type,value
N wallet NftItem 173dfaf3 address,owner_address,index,collection_address,name,description,image,image_small,content_url,lottie,attributes,extra,gift
N wallet NftItems 794d486f items,next_offset
N auth FirebasePnvIntent df5ac00c nonce,digital_credential_payload
N wallet CardSticker f3010cba coordinates,nft
N wallet Card 8ed043b1 address,balance,stickers,bg_nft_item
N payments StarGiftDepositPayload 725bb4eb nft_address,payload,amount
N messages BotWidgetQueryAnswer 95b73023 result
N messages WidgetPublicDataNotModified b9196e57 period
N messages WidgetPublicData 4493bff hash,data,period
"""
