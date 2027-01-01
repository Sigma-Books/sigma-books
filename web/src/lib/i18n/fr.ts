// Catalogue de messages en français : la langue de référence, complète. Les autres catalogues
// (`en.ts`, `pt.ts`, `es.ts`) ne contiennent que ce qui est traduit ; le reste retombe sur celui-ci.
// Un message est un modèle où `{nom}` est remplacé par un paramètre. Aucune donnée du serveur
// ni de la requête ne figure dans un message : seulement des codes stables traduits.

export const fr = {
	// Erreurs générales de l'API (`api/erreurs.ts`).
	'motif.mot_de_passe_trop_court': 'Le mot de passe est trop court (12 caractères au moins).',
	'motif.mot_de_passe_trop_long': 'Le mot de passe est trop long (128 caractères au plus).',
	'motif.mot_de_passe_compromis':
		'Ce mot de passe figure dans une liste de mots de passe compromis.',
	'motif.code_invalide': 'Le code est invalide ou a déjà été utilisé.',
	'motif.jeton_enrolement_invalide': 'La préparation a expiré. Recommencez l’enrôlement.',
	'motif.facteurs_refuses': 'La vérification a échoué.',
	'motif.lien_invalide': 'Ce lien est invalide, expiré ou déjà utilisé.',
	'motif.aucune_passkey': 'Aucune passkey n’est enregistrée sur ce compte.',
	'motif.passkey_refusee': 'La passkey n’a pas été acceptée. Recommencez.',
	'motif.passkey_deja_enregistree': 'Cet appareil ou cette clé est déjà enregistré.',
	'motif.passkeys_max': 'Le nombre maximal de passkeys est atteint.',
	'motif.dernier_facteur': 'Impossible : ce serait votre dernier moyen de connexion.',
	'motif.deja_membre': 'Cette personne est déjà membre du cabinet.',
	'motif.invitation_en_cours': 'Une invitation est déjà en attente pour cette adresse.',
	'motif.invitation_non_en_attente': 'Cette invitation n’est plus en attente.',
	'motif.action_sur_soi_meme': 'Cette action ne peut pas porter sur votre propre compte.',
	'motif.dernier_administrateur': 'Impossible : le cabinet doit garder un administrateur actif.',
	'motif.reinitialisation_en_cours': 'Une réinitialisation est déjà en attente pour ce membre.',
	'motif.reinitialisation_non_en_attente': 'Cette réinitialisation n’est plus en attente.',
	'motif.compte_existant':
		'Un compte existe déjà pour cette adresse. Connectez-vous, puis acceptez l’invitation.',
	'motif.membre_d_un_autre_cabinet':
		'Ce membre appartient aussi à un autre cabinet : sa réinitialisation est impossible ici.',
	'motif.aucun_changement': 'Rien à changer : l’état demandé est déjà celui du serveur.',

	// Codes de l'API sans motif précis.
	'erreur.requete_invalide': 'La demande est invalide.',
	'erreur.lot_trop_grand':
		'Le lot compte trop de propositions pour cette instance : désélectionnez-en (la limite est affichée au-dessus de la liste).',
	'erreur.non_authentifie': 'Votre session est fermée ou a expiré. Reconnectez-vous.',
	'erreur.interdit': 'Action refusée par le serveur.',
	'erreur.introuvable': 'Élément introuvable.',
	'erreur.methode_non_admise': 'Opération non prise en charge par le serveur.',
	'erreur.corps_trop_grand': 'La demande est trop volumineuse.',
	'erreur.trop_de_requetes': 'Trop de demandes. Réessayez dans un instant.',
	'erreur.trop_de_requetes_delai': 'Trop de demandes. Réessayez dans {secondes} s.',
	'erreur.erreur_interne': 'Erreur du serveur. Réessayez plus tard.',
	'erreur.delai_depasse': 'Le serveur n’a pas répondu à temps. Réessayez.',
	'erreur.reseau': 'Serveur injoignable. Vérifiez votre connexion.',
	'erreur.reponse_invalide': 'Réponse inattendue du serveur.',
	'erreur.conflit': 'Action impossible dans l’état actuel.',
	'erreur.refus': 'La saisie a été refusée.',

	// Motifs de la saisie, du brouillard, de la validation et de la contre-passation.
	'saisie.motif.journal_inconnu': 'Ce journal n’existe pas dans le dossier.',
	'saisie.motif.journal_sans_saisie': 'Ce journal n’accepte pas la saisie manuelle.',
	'saisie.motif.date_hors_exercice': 'Cette date n’appartient à aucun exercice du dossier.',
	'saisie.motif.date_valeur_non_anterieure':
		'La date de valeur doit être antérieure à la date comptable.',
	'saisie.motif.trop_de_lignes': 'L’écriture comporte trop de lignes.',
	'saisie.motif.compte_inconnu': 'Ce compte n’existe pas dans le plan du dossier.',
	'saisie.motif.compte_inactif': 'Ce compte est désactivé.',
	'saisie.motif.compte_de_regroupement':
		'Ce compte est un compte de regroupement : choisissez un compte de détail.',
	'saisie.motif.montant_invalide':
		'Ce montant est refusé (il doit être strictement positif et dans les bornes).',
	'saisie.motif.tiers_inconnu': 'Ce tiers n’existe pas dans le dossier.',
	'saisie.motif.tiers_inactif': 'Ce tiers est désactivé.',
	'saisie.motif.compte_hors_fiche_du_tiers': 'Ce tiers ne peut pas être porté par ce compte.',
	'saisie.motif.brouillon_perime':
		'Ce brouillon a été modifié par quelqu’un d’autre depuis que vous l’avez ouvert. Rechargez-le pour voir sa version actuelle.',
	'saisie.motif.date_dans_periode_cloturee':
		'Cette date tombe dans une période ou un exercice clôturé.',
	'saisie.motif.journal_non_admis_en_cloture':
		'Ce journal n’est pas admis pendant la clôture de l’exercice.',
	'saisie.motif.aucun_changement': 'Rien n’a changé : il n’y a rien à enregistrer.',
	'saisie.motif.drapeau_inchange': 'Le drapeau « à revoir » est déjà dans l’état demandé.',
	'saisie.motif.revue_par_le_poseur':
		'Le drapeau doit être levé par une autre personne que celle qui l’a posé.',
	'saisie.motif.piece_ecartee': 'Cette pièce a été écartée : elle ne peut plus être jointe.',
	'saisie.motif.piece_deja_liee': 'Cette pièce est déjà jointe à ce brouillon.',
	'saisie.motif.doublon_deja_decide':
		'Une décision a déjà été prise sur ce doublon : rechargez la file.',
	'saisie.motif.piece_deja_absorbee':
		'La pièce à conserver a déjà été absorbée par une autre fusion.',
	'saisie.motif.doublon_fusion_sans_effet':
		'La fusion n’a rien à joindre : la pièce conservée n’a ni brouillon ni écriture validée.',
	'saisie.motif.brouillon_absent':
		'Cette proposition n’existe plus ou n’appartient pas à ce dossier : rechargez la file.',
	'saisie.motif.origine_non_ia': 'Ce brouillon n’est pas une proposition de l’IA.',
	'saisie.motif.proposition_non_rejetable':
		'Cette proposition ne peut plus être rejetée : la pièce n’est plus en attente de validation. Rechargez la file.',
	'saisie.motif.proposition_deja_rejetee':
		'Cette proposition a déjà été rejetée avec un autre motif : rechargez la file.',
	'saisie.motif.piece_non_retraitable':
		'Pièce non retraitable : elle n’est pas en traitement manuel, ou l’analyse est désactivée.',
	'saisie.motif.piece_en_quarantaine':
		'Cette pièce est en quarantaine : elle ne peut pas être affichée ni traitée.',
	'saisie.motif.piece_principale_existante': 'Ce brouillon a déjà une pièce principale.',
	'saisie.motif.piece_liee':
		'Cette pièce est jointe à un brouillon : elle ne peut pas être écartée.',
	'saisie.motif.trop_de_pieces': 'Trop de pièces sont jointes à ce brouillon.',
	'saisie.motif.lot_sans_ecriture_a_valider':
		'Aucune écriture du lot ne peut être validée : toutes sont marquées « à revoir ».',
	'saisie.motif.lot_refuse':
		'Le lot est refusé : rien n’a été validé. Corrigez les écritures listées ci-dessous.',
	'saisie.motif.periode_verrouillee':
		'La période est verrouillée : déverrouillez-la ou changez la date.',
	'saisie.motif.periode_cloturee': 'La période est clôturée.',
	'saisie.motif.exercice_cloture': 'L’exercice est clôturé.',
	'saisie.motif.exercice_en_cloture': 'L’exercice est en clôture : ce journal n’est pas admis.',
	'saisie.motif.date_valeur_dans_periode_ouverte':
		'La date de valeur tombe dans une période encore ouverte.',
	'saisie.motif.date_valeur_dans_periode_verrouillee':
		'La date de valeur tombe dans une période verrouillée.',
	'saisie.motif.periode_accueil_verrouillee':
		'La période qui doit accueillir l’opération tardive est verrouillée.',
	'saisie.motif.operation_tardive_mal_datee': 'L’opération tardive est mal datée.',
	'saisie.motif.sequence_epuisee': 'La numérotation du journal est épuisée.',
	'saisie.motif.ecriture_desequilibree':
		'L’écriture n’est pas équilibrée : total des débits différent du total des crédits.',
	'saisie.motif.ecriture_une_seule_ligne': 'Une écriture doit comporter au moins deux lignes.',
	'saisie.motif.ecriture_vide': 'L’écriture ne comporte aucune ligne.',
	'saisie.motif.validation_compte_inconnu': 'Un compte de l’écriture n’existe pas dans le plan.',
	'saisie.motif.validation_compte_inactif': 'Un compte de l’écriture est désactivé.',
	'saisie.motif.validation_compte_tresorerie_archive':
		'Le compte de trésorerie de ce journal est archivé : désarchivez-le pour comptabiliser cette écriture (le brouillon reste modifiable).',
	'saisie.motif.validation_compte_de_regroupement':
		'Un compte de l’écriture est un compte de regroupement.',
	'saisie.motif.tiers_manquant': 'Une ligne sur un compte collectif n’a pas de tiers.',
	'saisie.motif.justification_manquante':
		'Aucune pièce justificative n’est jointe : joignez-en une avant de valider.',
	'saisie.motif.validation_journal_inconnu': 'Le journal de l’écriture n’existe pas.',
	'saisie.motif.validation_journal_sans_saisie':
		'Le journal de l’écriture n’accepte pas la saisie.',
	'saisie.motif.validation_date_hors_exercice':
		'La date de l’écriture n’appartient à aucun exercice.',
	'saisie.motif.validation_date_valeur_non_anterieure':
		'La date de valeur doit être antérieure à la date comptable.',
	'saisie.motif.montant_echelle_excessive': 'Un montant a trop de décimales.',
	'saisie.motif.ecriture_invalide': 'L’écriture est invalide (montant ou texte refusé).',
	'saisie.motif.ecriture_non_representable':
		'L’écriture ne peut pas être enregistrée sous la forme figée requise.',
	'saisie.motif.type_non_admis': 'Ce type de fichier n’est pas admis (PDF, JPEG ou PNG seulement).',
	'saisie.motif.facteurs_refuses': 'Mot de passe ou code refusé.',
	'saisie.motif.code_invalide': 'Code refusé.',
	'saisie.motif.pays_inconnu': 'Ce pays n’est pas proposé par le serveur.',
	'saisie.motif.devise_tenue_inconnue': 'Cette devise de tenue n’est pas proposée par le serveur.',
	'saisie.motif.fuseau_inconnu': 'Ce fuseau horaire n’est pas proposé par le serveur.',
	'saisie.motif.contexte_dossier_invalide':
		'Le contexte du dossier est refusé : langue, forme juridique ou identifiants légaux invalides (types du pays, valeurs de 1 à 64 caractères, un identifiant par type).',
	'saisie.motif.dossier_deja_ecritures':
		'Le dossier a déjà une écriture validée : le pays, la devise de tenue et les identifiants légaux ne sont plus modifiables.',
	'saisie.motif.dossier_brouillard_non_vide':
		'Le dossier contient des brouillons : supprimez-les avant de changer le pays ou la devise de tenue.',
	'saisie.motif.contexte_dossier_modifie':
		'Le contexte du dossier a changé pendant l’opération. Rechargez la page et recommencez.',
	'saisie.motif.brouillon_devise_tenue_perimee':
		'Ce brouillon a été saisi dans une autre devise de tenue : il ne peut plus être validé, refaites-le.',
	'saisie.motif.montant_echelle_devise_tenue':
		'Un montant a plus de décimales que la devise de tenue du dossier n’en admet.',
	'saisie.motif.validation_montant_echelle_devise_tenue':
		'Un montant de l’écriture a plus de décimales que la devise de tenue du dossier n’en admet.',
	'saisie.motif.dossier_parametres_fiscaux_propres':
		'Le dossier a des versions de paramètres fiscaux propres : son pays ne peut plus changer.',
	'saisie.motif.dossier_pieces_presentes':
		'Le dossier a des pièces justificatives : son pays ne peut plus changer.',
	'saisie.motif.parametres_date_effet_lointaine':
		'La date d’effet est trop lointaine : au plus un an après le jour du dossier.',
	'saisie.motif.parametres_aucun_changement':
		'La version ne change ni taux ni régime : il n’y a rien à enregistrer.',
	'saisie.motif.parametres_taux_invalide':
		'Un taux est refusé : décimal supérieur à 0 et au plus 100, sans zéro superflu.',
	'saisie.motif.parametres_role_inconnu':
		'Un taux porte sur un rôle que la version de base ignore.',
	'saisie.motif.parametres_regime_inconnu':
		'Un régime retiré n’est pas offert par la version de base.',
	'saisie.motif.parametres_regime_non_retirable':
		'Un régime exonéré ou qui a des motifs ne peut pas être retiré.',
	'saisie.motif.parametres_motif_invalide':
		'Le motif est refusé : 1 à 400 octets, sans caractère de contrôle.',
	'saisie.motif.parametres_periode_invalide': 'La date de fin est antérieure à la date d’effet.',
	'saisie.motif.parametres_aucune_base':
		'Aucune version du pays ne s’applique à la date d’effet : elle ne peut pas servir de base.',
	'saisie.motif.parametres_pays_sans_paquet':
		'Le pays du dossier n’a aucun paquet de paramètres fiscaux : aucune version propre n’est possible.',
	'saisie.motif.parametres_date_effet_cloturee':
		'La date d’effet tombe dans une période clôturée ou un exercice clos.',
	'saisie.motif.parametres_date_effet_anterieure':
		'La date d’effet doit être postérieure à celle de la dernière version propre du dossier.',
	'saisie.motif.parametres_regime_utilise':
		'Un régime retiré est utilisé par une écriture validée de la période d’application.',
	'saisie.motif.parametres_trop_de_versions':
		'Le dossier a atteint le nombre maximal de versions propres.',
	'saisie.motif.etiquette_invalide':
		'L’étiquette fiscale d’une ligne est refusée par les paramètres applicables à la date de l’écriture.',
	'saisie.motif.parametres_fiscaux_absents':
		'Aucun paramètre fiscal ne s’applique à cette date : une ligne ne peut pas porter d’étiquette fiscale.',
	'saisie.motif.validation_parametres_fiscaux_absents':
		'Aucun paramètre fiscal ne s’applique à la date de l’écriture : une ligne étiquetée ne peut pas être validée.',
	'saisie.ligne': 'Ligne {ligne} : {message}',

	// Contrôles de forme du contexte du dossier (`contexte-saisie.ts`).
	'contexte.probleme.pays_absent': 'Choisissez un pays.',
	'contexte.probleme.pays_inconnu': 'Ce pays n’est pas dans la liste.',
	'contexte.probleme.devise_inconnue': 'Choisissez une devise de la liste.',
	'contexte.probleme.fuseau_inconnu': 'Choisissez un fuseau horaire de la liste.',
	'contexte.probleme.langue_invalide': 'La langue n’a pas une forme valide (par exemple « fr »).',
	'contexte.probleme.caractere_de_controle': 'Ce texte contient un caractère de contrôle.',
	'contexte.probleme.forme_trop_longue': 'La forme juridique compte {max} caractères au plus.',
	'contexte.probleme.valeur_trop_longue': 'Cette valeur compte {max} caractères au plus.',
	'contexte.probleme.trop_d_identifiants': 'Au plus {max} identifiants légaux.',
	'contexte.probleme.nom_absent': 'Le nom du dossier est obligatoire.',
	'contexte.probleme.nom_trop_long': 'Le nom du dossier compte {max} caractères au plus.',
	'contexte.probleme.debut_invalide': 'Saisissez une date de début d’activité valide.',
	'contexte.probleme.annee_invalide': 'Saisissez l’année sur quatre chiffres.',
	'contexte.probleme.annee_hors_bornes':
		'Un dossier repris porte sur l’année en cours ou la précédente ({min} ou {max}, d’après le fuseau choisi).',
	'contexte.probleme.debut_hors_bornes':
		'Le début d’activité d’une entité nouvelle doit tomber entre {min} et {max} (d’après le fuseau choisi).',
	'contexte.probleme.prolongation_impossible':
		'Un premier exercice qui finit l’année suivante n’est admis que si l’activité débute à partir du 1er juillet.',
	'contexte.identifiants_retires':
		'Non admis pour le pays choisi, donc non enregistrés : {types}. Leurs valeurs sont gardées ici si vous revenez au pays d’origine.',
	'contexte.creation_incertaine':
		'Le serveur a répondu, mais sa réponse est illisible : le dossier a peut-être été créé. La liste est rechargée, vérifiez-la avant de recommencer.',

	// Paramètres fiscaux du dossier : contrôles de forme de la création d'une version propre.
	'parametres.probleme.date_effet_invalide': 'Saisissez une date d’effet valide.',
	'parametres.probleme.date_effet_lointaine':
		'La date d’effet ne peut pas dépasser le {limite} (un an après le jour du dossier).',
	'parametres.probleme.date_effet_anterieure':
		'La date d’effet doit être postérieure au {derniere}, date d’effet de la dernière version propre.',
	'parametres.probleme.date_fin_invalide': 'Saisissez une date de fin valide, ou laissez-la vide.',
	'parametres.probleme.date_fin_anterieure': 'La date de fin précède la date d’effet.',
	'parametres.probleme.motif_invalide':
		'Le motif est obligatoire : {max} octets au plus, sans caractère de contrôle.',
	'parametres.probleme.taux_invalide':
		'Taux refusé : décimal supérieur à 0 et au plus 100, sans zéro de tête ni zéro final.',
	'parametres.probleme.aucun_changement': 'Changez au moins un taux ou retirez au moins un régime.',
	'parametres.probleme.trop_de_versions':
		'Le dossier a atteint le nombre maximal de versions propres ({max}).',
	'parametres.probleme.aucune_version_applicable':
		'Aucune version du pays ne s’applique à cette date : elle ne peut pas servir de base.',
	'parametres.avertissement.ecritures_deja_validees':
		'{nombre} écriture(s) validée(s) sont déjà datées dans la période d’application. Elles gardent la version de paramètres enregistrée : cette période porte donc deux jeux de taux.',
	'parametres.retroactive_avant':
		'Des écritures validées peuvent déjà être datées dans la période d’application (de la date d’effet à la date de fin, ou sans fin). Elles gardent la version de paramètres enregistrée : une même période pourra porter deux jeux de taux. Le nombre d’écritures concernées est indiqué après la création.',
	'parametres.reauth_annulee': 'Création annulée : la ré-authentification n’a pas eu lieu.',
	'parametres.creation_incertaine':
		'Le serveur a répondu, mais sa réponse est illisible : la version a peut-être été créée. La liste est rechargée, vérifiez-la avant de recommencer.',
	'parametres.sans_fin':
		'Sans date de fin, cette version reste applicable et masque les versions suivantes du pays tant qu’elle s’applique.',
	'parametres.immuable':
		'Une version créée ne se modifie ni ne se supprime : une correction est une nouvelle version.',

	// Avertissements d'une validation réussie (l'écriture est validée malgré tout).
	'avertissement.echeance_de_cloture_depassee':
		'L’échéance de clôture de la période commençant le {periode} était le {echeance} : pensez à clôturer cette période.',
	'avertissement.compte_tresorerie_absent':
		'L’écriture du journal {journal} ne mouvemente pas son compte de trésorerie {compte}.',
	'avertissement.inconnu':
		'Le serveur signale un avertissement que cette version de l’interface ne sait pas expliquer.',
	'avertissement.titre.une': 'Écriture validée, avec avertissement :',
	'avertissement.titre.lot': 'Écritures validées, avec avertissements :',
	'avertissement.ecriture': '{numero} : {message}',
	'avertissement.suite': '… et {nombre} autre(s) avertissement(s).',

	// Éditions, intégrité, alertes.
	'anomalie.code.rang_discontinu':
		'Rang discontinu : une écriture manque ou a été insérée dans la chaîne.',
	'anomalie.code.precedente_incorrecte':
		'L’empreinte précédente de l’écriture ne correspond pas à la précédente de la chaîne.',
	'anomalie.code.empreinte_alteree':
		'L’empreinte stockée ne correspond pas au texte stocké de l’écriture.',
	'anomalie.code.contenu_illisible': 'Le texte stocké de l’écriture est illisible.',
	'anomalie.code.colonne_differente': 'Une colonne de l’écriture diffère de son texte stocké.',
	'anomalie.code.tete_absente': 'La tête de chaîne n’est pas enregistrée.',
	'anomalie.code.tete_differente': 'La tête enregistrée diffère de la tête recalculée.',
	'anomalie.code.tete_rang_different':
		'Le rang de la tête enregistrée diffère du nombre d’écritures.',
	'anomalie.code.jeton_hors_chaine':
		'Un jeton d’horodatage atteste une chaîne que la base ne contient pas.',
	'anomalie.code.jeton_invalide': 'La signature d’un jeton d’horodatage est invalide.',
	'anomalie.code.jeton_refuse': 'Un jeton d’horodatage n’est pas accepté (témoin ou autorité).',
	'anomalie.avec_code': 'Anomalie « {code} ».',
	'anomalie.inconnue': 'Anomalie inconnue.',
	'edition.trop_volumineuse':
		'L’édition dépasse {limite} écritures : restreignez la période (dates du et au) ou filtrez par journal ou par compte, puis réessayez.',
	'edition.trop_volumineuse_sans_limite':
		'L’édition dépasse la limite du serveur : restreignez la période (dates du et au) ou filtrez par journal ou par compte, puis réessayez.',
	'edition.filtre_refuse':
		'Le serveur a refusé le filtre : vérifiez l’exercice, les dates (dans l’exercice), les comptes et les journaux.',
	'edition.interdit':
		'Votre rôle ne permet pas de consulter cette édition, ou ce dossier ne vous est pas affecté.',
	'integrite.interdit':
		'Accès réservé aux administrateurs, valideurs et auditeurs affectés au dossier.',
	'integrite.delai':
		'La vérification n’a pas abouti à temps : le serveur est très sollicité. Réessayez dans un instant.',
	'edition.export_annule': 'Export annulé : la ré-authentification n’a pas eu lieu.',
	'edition.export_impossible': 'Le fichier n’a pas pu être préparé.',

	// Libellés des éditions.
	'edition.nature.balance': 'Balance',
	'edition.nature.grand-livre': 'Grand livre',
	'edition.nature.journaux': 'Journaux',
	'edition.nature.centralisateur': 'Centralisateur',
	'edition.colonne.ouverture_debit': 'Ouverture débit',
	'edition.colonne.ouverture_credit': 'Ouverture crédit',
	'edition.colonne.mouvements_debit': 'Mouvements débit',
	'edition.colonne.mouvements_credit': 'Mouvements crédit',
	'edition.colonne.total_debit': 'Total débit',
	'edition.colonne.total_credit': 'Total crédit',
	'edition.colonne.solde_debiteur': 'Solde débiteur',
	'edition.colonne.solde_crediteur': 'Solde créditeur',
	'edition.format.2': 'Balance de travail à 2 colonnes (soldes)',
	'edition.format.4': 'Balance de travail à 4 colonnes (totaux et soldes)',
	'edition.format.6': 'Balance générale à 6 colonnes (AUDCIF art. 19)',
	'edition.format.8': 'Balance de travail à 8 colonnes',
	'edition.exclus.desequilibres': '{nombre} déséquilibré(s)',
	'edition.exclus.illisibles': '{nombre} illisible(s)',
	'edition.exclus':
		'Édition provisoire incomplète : {total} brouillon(s) n’ont pas pu être pris en compte ({details}).',
	'statut.ouverte': 'ouverte',
	'statut.verrouillee': 'verrouillée',
	'statut.cloturee': 'clôturée',
	'unite.brouillon.one': 'brouillon',
	'unite.brouillon.other': 'brouillons',
	'unite.jour.one': 'jour',
	'unite.jour.other': 'jours',
	'alerte.brouillard':
		'Journal {journal} : {brouillons} non validé(s) pour la période du {debut} au {fin}, en retard de {retard} (le plus ancien date du {ancienne}).',
	'alerte.periode': 'période du {debut} au {fin} (exercice {exercice}, {statut})',
	'alerte.echeance_depassee':
		'Échéance de clôture dépassée de {jours} pour la {periode} : échéance le {echeance}.',
	'alerte.echeance_proche': 'Échéance de clôture le {echeance}, dans {jours}, pour la {periode}.',
	'filtre.exercice': 'Le code de l’exercice comporte quatre chiffres (par exemple 2026).',
	'filtre.du': 'La date de début n’est pas une date valide.',
	'filtre.au': 'La date de fin n’est pas une date valide.',
	'filtre.bornes_inversees': 'La date de début est postérieure à la date de fin.',
	'filtre.comptes': 'Un numéro de compte du filtre est illisible.',
	'filtre.journaux':
		'Un code de journal du filtre est illisible (1 à {max} majuscules ou chiffres).',
	'filtre.trop_de_comptes': 'Au plus {max} comptes dans le filtre.',
	'filtre.trop_de_journaux': 'Au plus {max} journaux dans le filtre.',
	'filtre.comptes_exemple': 'Numéros de compte, séparés par des virgules',
	'edition.exercice_dates': 'exercice {code} (du {debut} au {fin})',
	'edition.exercice_code': 'exercice {code}',

	// Saisie.
	'saisie.probleme.montant_illisible':
		'Montant illisible : saisissez un nombre positif, séparateur décimal « {decimal} », milliers par groupes de trois chiffres (par exemple {exemple}).',
	'saisie.probleme.montant_decimales':
		'Trop de décimales : la devise {devise} en admet {decimales} au plus (par exemple {exemple}). Vérifiez le séparateur décimal « {decimal} ».',
	'saisie.probleme.debit_et_credit':
		'Une ligne ne porte qu’un montant : débit ou crédit, pas les deux.',
	'saisie.probleme.montant_absent': 'Cette ligne n’a ni débit ni crédit.',
	'saisie.probleme.compte_absent': 'Cette ligne n’a pas de compte.',
	'saisie.aide_piece':
		'Saisie par pièce : une écriture à la fois, avec ses pièces justificatives. Le montant en devise et l’étiquette fiscale ({taxe}) ne sont pas saisissables ici.',
	'taxe.sigle': 'TVA',

	// Contre-passation.
	'contre_passation.libelle_defaut': 'Contre-passation de {numero}',
	'contre_passation.motif_defaut': 'Contre-passation de {numero}',

	// Export CSV des éditions.
	'csv.dossier': 'Dossier',
	'csv.devise': 'Devise',
	'csv.mode': 'Mode',
	'csv.mode.provisoire': 'provisoire',
	'csv.mode.definitif': 'définitif',
	'csv.exercice': 'Exercice',
	'csv.periode': 'Période',
	'csv.brouillons_exclus': 'Brouillons exclus',
	'csv.compte': 'Compte',
	'csv.tronc': 'Tronc',
	'csv.totaux': 'Totaux',
	'csv.date': 'Date',
	'csv.journal': 'Journal',
	'csv.numero': 'Numéro',
	'csv.date_valeur': 'Date de valeur',
	'csv.libelle': 'Libellé',
	'csv.tiers': 'Tiers',
	'csv.debit': 'Débit',
	'csv.credit': 'Crédit',
	'csv.solde': 'Solde',
	'csv.solde_ouverture': 'Solde d’ouverture',
	'csv.totaux_solde_final': 'Totaux et solde final',
	'csv.totaux_journal': 'Totaux du journal',
	'csv.rubrique': 'Rubrique',
	'csv.mois': 'Mois',
	'csv.mouvements': 'Mouvements',
	'csv.a_nouveaux': 'À-nouveaux',
	'csv.par_compte': '{rubrique} (par compte)',
	'csv.total_du_mois': '{rubrique} (total du mois)',
	'csv.total': '{rubrique} (total)',
	'csv.options': 'Options du fichier CSV',
	'csv.option_separateur': 'Séparateur de colonnes',
	'csv.option_decimal': 'Séparateur décimal',
	'csv.option_bom': 'Marque d’ordre des octets UTF-8 (lecture directe par Excel)',
	'csv.sep.pointvirgule': 'point-virgule ( ; )',
	'csv.sep.virgule': 'virgule ( , )',
	'csv.sep.tabulation': 'tabulation',
	'csv.dec.virgule': 'virgule ( , )',
	'csv.dec.point': 'point ( . )',

	// Lettrage manuel et échéancier (L3, `api/lettrage.ts`, `api/echeancier.ts`) : motifs du serveur.
	'saisie.motif.lettrage_ligne_inconnue':
		'Une des lignes choisies est inconnue dans ce dossier (ou n’est pas validée).',
	'saisie.motif.lettrage_comptes_differents':
		'Les lignes choisies ne sont pas toutes sur le même compte.',
	'saisie.motif.lettrage_compte_non_lettrable': 'Ce compte n’est pas lettrable.',
	'saisie.motif.lettrage_ligne_en_double': 'Une ligne est citée deux fois dans la sélection.',
	'saisie.motif.lettrage_sens_manquant':
		'Il faut au moins une ligne au débit et une ligne au crédit pour lettrer.',
	'saisie.motif.lettrage_tiers_differents':
		'Les lignes choisies ne portent pas toutes le même tiers.',
	'saisie.motif.lettrage_devise_etrangere':
		'Une ligne en devise étrangère ne peut pas être lettrée pour l’instant.',
	'saisie.motif.lettrage_motif_invalide':
		'Le motif est vide, trop long ou contient des caractères non admis.',
	'saisie.motif.lettrage_trop_de_lignes': 'Trop de lignes dans un seul lettrage.',
	'saisie.motif.lettrage_ligne_soldee':
		'Une des lignes est déjà soldée (ou le lettrage dépasse son résiduel) : relisez les lignes.',
	'saisie.motif.lettrage_exercice_clos':
		'Dé-lettrage refusé : la date de ce lettrage tombe dans un exercice clos.',
	'saisie.motif.lettrage_deja_rompu': 'Ce lettrage est déjà rompu (dé-lettré).',
	'saisie.motif.condition_reglement_invalide':
		'La condition de règlement est refusée : vérifiez le code, le libellé et les termes.',
	'saisie.motif.condition_reglement_code_deja_utilise':
		'Une condition de règlement porte déjà ce code.',
	'saisie.motif.echeance_motif_invalide':
		'Le motif est vide, trop long ou contient des caractères non admis.',
	'saisie.motif.echeance_sans_tiers': 'Cette ligne n’a pas de tiers : elle n’a pas d’échéance.',
	'saisie.motif.echeance_soldee': 'Cette ligne est soldée : son échéance ne se révise plus.',
	'saisie.motif.echeance_revision_concurrente':
		'Une autre révision de cette échéance vient d’être enregistrée. Les échéances ont été relues : vérifiez et recommencez.',
	'lettrage.avertissement.lettrage_non_rompable':
		'Lettrage enregistré, mais son exercice est déjà clos : le serveur refusera de le dé-lettrer.',
	'lettrage.avertissement.inconnu': 'Avertissement du serveur non reconnu par l’interface.',
	'lettrage.origine.manuelle': 'Manuel',
	'lettrage.origine.automatique': 'Automatique',
	'lettrage.origine.proposition_validee': 'Proposition validée',

	// Trésorerie, relevés, prélèvements, rapprochement (L3-29) : motifs du serveur.
	'saisie.motif.journal_deja_tresorerie':
		'Ce journal ou ce compte est déjà celui d’un compte de trésorerie.',
	'saisie.motif.numerotation_tresorerie_epuisee':
		'La numérotation assistée est épuisée : indiquez vous-même le segment du compte et le code du journal.',
	'saisie.motif.dossier_arretes_de_caisse':
		'La devise de tenue ne se change plus : un arrêté de caisse a été enregistré.',
	'saisie.motif.tresorerie_type_incoherent':
		'Le type demandé ne correspond pas au type que les données associent au compte de ce journal.',
	'saisie.motif.tresorerie_devise_etrangere':
		'Un compte de trésorerie en devise étrangère n’est pas pris en charge pour l’instant : la devise est celle de tenue du dossier.',
	'saisie.motif.tresorerie_pas_une_caisse': 'Seule une caisse a un plafond et des comptes d’écart.',
	'saisie.motif.tresorerie_parametre_invalide':
		'Un paramètre est refusé : un plafond est un montant strictement positif, réservé aux caisses.',
	'saisie.motif.releve_profils_max':
		'Le nombre maximal de profils d’import du dossier est atteint.',
	'saisie.motif.releve_profil_versions_max':
		'Le nombre maximal de versions de ce profil est atteint.',
	'saisie.motif.releve_deja_importe':
		'Ce fichier (ou toutes ses lignes) a déjà été importé : aucune ligne nouvelle. Les imports précédents sont dans la liste des imports.',
	'saisie.motif.releve_regles_max': 'Le nombre maximal de règles de suggestion est atteint.',
	'saisie.motif.releve_regle_versions_max':
		'Le nombre maximal de versions de cette règle est atteint.',
	'saisie.motif.releve_compte_attente_non_designe':
		'Aucun compte d’attente n’est désigné pour le dossier : désignez-en un avant de proposer des brouillons pour des lignes sans règle.',
	'saisie.motif.releve_aucune_proposition':
		'Aucune proposition de brouillon n’a pu être faite : les lignes ignorées sont listées ci-dessous.',
	'saisie.motif.prelevement_compte_non_designe':
		'Le compte d’un rôle du prélèvement n’est pas désigné pour le dossier : désignez-le avant de proposer.',
	'saisie.motif.prelevement_aucune_proposition':
		'Aucune proposition n’a pu être faite : les opérations ignorées sont listées ci-dessous.',
	'saisie.motif.prelevement_regle_versions_max':
		'Le nombre maximal de versions du paramétrage de prélèvement de cette règle est atteint.',
	'saisie.motif.pointage_ligne_deja_pointee':
		'Une des lignes est déjà pointée en totalité : relisez les lignes.',
	'saisie.motif.pointage_residuel_depasse':
		'Le montant d’un lien dépasse ce qui reste à pointer sur sa ligne : relisez les lignes.',
	'saisie.motif.pointage_deja_rompu': 'Ce pointage est déjà rompu.',
	'saisie.motif.pointage_aucune_proposition':
		'Aucune proposition validée ne peut être pointée pour l’instant.',
	'saisie.motif.etat_rapprochement_trop_volumineux':
		'L’état de rapprochement est trop volumineux pour être calculé (limite de l’instance).',
	'saisie.motif.releve_fichier_trop_grand':
		'Le fichier dépasse la taille admise par l’instance pour un relevé.',
	'saisie.motif.releve_octet_nul':
		'Le fichier contient un octet nul : ce n’est pas un fichier texte.',
	'saisie.motif.releve_encodage_invalide':
		'Le fichier n’est pas lisible dans l’encodage du profil.',
	'saisie.motif.releve_caractere_de_controle':
		'Le fichier contient un caractère de contrôle non admis.',
	'saisie.motif.releve_ligne_trop_longue': 'Une ligne du fichier est trop longue.',
	'saisie.motif.releve_trop_de_lignes': 'Le fichier a plus de lignes que l’instance n’en admet.',
	'saisie.motif.releve_trop_de_colonnes': 'Une ligne a plus de colonnes que l’instance n’en admet.',
	'saisie.motif.releve_cellule_trop_longue': 'Une cellule du fichier est trop longue.',
	'saisie.motif.releve_guillemet_non_ferme':
		'Un guillemet n’est pas fermé en fin de fichier : le fichier semble tronqué.',
	'saisie.motif.releve_titres_absents':
		'Le profil désigne des colonnes par leur titre, mais le fichier n’a pas de ligne de titres.',
	'saisie.motif.releve_titre_introuvable':
		'Un titre de colonne du profil est introuvable dans le fichier.',
	'saisie.motif.releve_colonne_absente':
		'Une colonne du profil est absente d’une ligne du fichier.',
	'saisie.motif.releve_date_invalide': 'Une date du fichier n’a pas le format du profil.',
	'saisie.motif.releve_nombre_invalide':
		'Un nombre du fichier n’est pas lisible avec les séparateurs du profil.',
	'saisie.motif.releve_profil_illisible': 'Le profil est illisible.',
	'saisie.motif.releve_profil_encodage': 'L’encodage du profil n’est pas dans la liste admise.',
	'saisie.motif.releve_profil_delimiteur': 'Le délimiteur du profil est invalide.',
	'saisie.motif.releve_profil_guillemet': 'Le guillemet du profil est invalide.',
	'saisie.motif.releve_profil_separateur':
		'Un séparateur décimal ou de milliers du profil est invalide (ou ils sont identiques).',
	'saisie.motif.releve_profil_format_date': 'Le format de date du profil est invalide.',
	'saisie.motif.releve_profil_date_sans_annee':
		'Le format de date du profil n’a pas d’année : l’année n’est jamais devinée.',
	'saisie.motif.releve_profil_colonnes_montant':
		'Le profil doit désigner un montant signé, ou un débit et un crédit, mais pas les deux.',
	'saisie.motif.releve_profil_titre': 'Un titre de colonne du profil est invalide.',
	'saisie.motif.releve_profil_trop_grand': 'Le profil est trop grand.',
	'saisie.motif.releve_profil_nom': 'Le nom du profil est vide, trop long ou invalide.',
	'saisie.motif.releve_soldes_incoherents':
		'Import refusé : le solde de début plus les mouvements ne donne pas le solde de fin.',
	'saisie.motif.releve_confirmation_invalide':
		'Une ligne à confirmer n’est pas un doublon de ce fichier.',
	'saisie.motif.releve_regle_invalide': 'La règle est invalide.',
	'saisie.motif.releve_regle_motif': 'L’expression régulière de la règle est refusée.',
	'saisie.motif.releve_compte_attente_invalide':
		'Ce compte ne peut pas être le compte d’attente (compte de mouvement actif, ni collectif ni de trésorerie).',
	'saisie.motif.prelevement_regle_invalide': 'Le paramétrage de prélèvement est invalide.',
	'saisie.motif.prelevement_operation_invalide': 'Une opération à proposer est invalide.',
	'saisie.motif.prelevement_compte_invalide':
		'Ce compte ne peut pas porter ce rôle (compte de mouvement actif, ni collectif ni de trésorerie).',
	'saisie.motif.pointage_ligne_inconnue': 'Une des lignes citées est inconnue dans ce dossier.',
	'saisie.motif.pointage_autre_compte':
		'Une des lignes n’appartient pas à ce compte de trésorerie.',
	'saisie.motif.pointage_ligne_en_double': 'Une ligne est citée deux fois dans le pointage.',
	'saisie.motif.pointage_selection_vide':
		'Choisissez au moins une ligne de relevé et une ligne d’écriture.',
	'saisie.motif.pointage_montant_invalide':
		'Un montant de lien est invalide : nul, de mauvais signe ou avec trop de décimales.',
	'saisie.motif.pointage_desequilibre': 'Les montants des liens des deux côtés ne sont pas égaux.',
	'saisie.motif.pointage_trop_de_lignes': 'Trop de lignes dans un seul pointage.',
	'saisie.motif.pointage_motif_invalide':
		'Le motif est vide, trop long ou contient des caractères non admis.',
	'saisie.motif.pointage_devise_differente':
		'Une des lignes est dans une autre devise que celle du compte.',
	'saisie.motif.etat_rapprochement_date_future':
		'La date de l’état est postérieure au jour du dossier : un état d’un jour à venir ne prouverait rien.',
	// Rapprochement (L3-29, PR 18b) : niveaux, avertissements, ignorées, libellés.
	'rapprochement.niveau.certain': 'Certain',
	'rapprochement.niveau.probable': 'Probable',
	'rapprochement.niveau.possible': 'Possible',
	'rapprochement.niveau.a_justifier': 'À justifier',
	'rapprochement.origine.manuelle': 'Manuel',
	'rapprochement.origine.proposition_validee': 'Proposition validée',
	'rapprochement.avertissement.pointage_fige':
		'Ce pointage est pris dans un état de rapprochement figé : la rupture est enregistrée, mais l’état figé reste tel quel (il atteste ce qui a été calculé à son instant).',
	'rapprochement.avertissement.pointage_exercice_clos':
		'Une ligne de ce pointage est datée dans un exercice clos : l’état de clôture en dépend.',
	'rapprochement.avertissement.ouvertures_discordantes':
		'Les ouvertures ne concordent pas : aucun suspens ne l’explique. Cas typique : un élément en transit avant le premier relevé (chèque émis puis encaissé). Importez le relevé antérieur, ou pointez l’élément avec son encaissement.',
	'rapprochement.avertissement.a_nouveaux_presents':
		'Des à-nouveaux (ou des lignes d’un exercice antérieur) entrent dans l’ouverture comptable : le solde est cumulé depuis l’origine et peut les compter deux fois (limite connue avant la clôture).',
	'rapprochement.avertissement.ouverture_releve_inconnue':
		'Le solde de début du premier relevé est inconnu (ni déclaré, ni lu) : il est pris à zéro.',
	'rapprochement.avertissement.aucun_releve': 'Aucun relevé importé pour ce compte.',
	'rapprochement.avertissement.inconnu':
		'Le serveur signale un avertissement que cette version de l’interface ne sait pas expliquer.',
	'rapprochement.ignoree.proposition_non_validee':
		'la proposition n’est pas encore devenue une écriture validée.',
	'rapprochement.ignoree.devise_differente': 'devise lue différente de celle du compte.',
	'rapprochement.ignoree.ligne_de_tresorerie_absente':
		'l’écriture validée n’a pas de ligne sur le compte de trésorerie.',
	'rapprochement.ignoree.ligne_de_tresorerie_ambigue':
		'l’écriture validée a plusieurs lignes sur le compte de trésorerie.',
	'rapprochement.ignoree.deja_pointee': 'la ligne de relevé est déjà pointée.',
	'rapprochement.ignoree.ecriture_deja_pointee': 'la ligne d’écriture est déjà pointée.',
	'rapprochement.ignoree.residuels_differents':
		'les résiduels de la ligne de relevé et de la ligne d’écriture diffèrent.',
	'rapprochement.ignoree.inconnu': 'motif non reconnu par cette version de l’interface.',
	'rapprochement.source.declare': 'déclaré',
	'rapprochement.source.lu': 'lu dans le fichier',
	'rapprochement.source.inconnu': 'inconnu (pris à zéro)',
	'rapprochement.qualite.importe-non-certifie': 'relevé importé, non certifié',
	'echeancier.terme.solde': 'le solde',
	'echeancier.terme.pourcentage': '{valeur} %',
	'echeancier.terme.fixe': '{valeur} fixes',
	'echeancier.delai.jours': 'à {duree}',
	'echeancier.delai.fin_de_mois': 'à {duree} après la fin du mois',
	'echeancier.delai.fin_du_mois_suivant': 'à {duree} après la fin du mois suivant',
	'echeancier.delai.jour_du_mois_suivant': 'à {duree}, puis le {jour} du mois suivant',
	'echeancier.delai.jour_du_mois_suivant_fin': 'à {duree}, puis à la fin du mois suivant',
	'echeancier.statut.ouverte': 'Ouverte',
	'echeancier.statut.partiellement_reglee': 'Partiellement réglée',
	'echeancier.statut.soldee': 'Soldée',
	'echeancier.situation.a_echoir': 'À échoir',
	'echeancier.situation.echue': 'Échue',
	'echeancier.situation.soldee': 'Soldée',
	'echeancier.probleme.code_vide': 'Le code est obligatoire.',
	'echeancier.probleme.code_trop_long': 'Le code est trop long (20 caractères au plus).',
	'echeancier.probleme.libelle_vide': 'Le libellé est obligatoire.',
	'echeancier.probleme.libelle_trop_long': 'Le libellé est trop long (100 caractères au plus).',
	'echeancier.probleme.termes_vide': 'Il faut au moins un terme.',
	'echeancier.probleme.termes_trop_de_termes': 'Trop de termes.',
	'echeancier.probleme.terme_montant':
		'Terme {rang} : le pourcentage ou le montant est illisible (séparateur décimal du dossier).',
	'echeancier.probleme.terme_jours': 'Terme {rang} : le nombre de jours doit être un entier.',
	'echeancier.probleme.terme_jour':
		'Terme {rang} : le jour du mois doit être compris entre 0 et 31.',

	// Libellés des valeurs codées (`libelles.ts`).
	'role.administrateur': 'Administrateur',
	'role.valideur': 'Valideur',
	'role.collaborateur': 'Collaborateur',
	'role.auditeur': 'Auditeur',
	'methode.passkey': 'Passkey',
	'methode.secours': 'Mot de passe et TOTP',
	'methode.code_recuperation': 'Code de récupération',
	'methode.lien_enrolement': 'Lien d’enrôlement',
	'nature_session.complete': 'Complète',
	'nature_session.restreinte': 'Restreinte (enrôlement d’une passkey)',
	'nature_session.enrolement': 'Enrôlement',
	'reinitialisation.appareil_perdu': 'Appareil perdu',
	'reinitialisation.facteurs_perdus': 'Moyens de connexion perdus',
	'reinitialisation.compte_compromis': 'Compte compromis',
	'reinitialisation.depart_reprise': 'Départ ou reprise du poste',
	'reinitialisation.autre': 'Autre motif',

	// Tiers (ADR 0031) : types, statuts, contrôles de forme, avertissements, erreurs.
	'tiers.type.client': 'Client',
	'tiers.type.fournisseur': 'Fournisseur',
	'tiers.type.salarie': 'Salarié',
	'tiers.type.associe': 'Associé',
	'tiers.type.autre': 'Autre',
	'tiers.contact.telephone': 'Téléphone',
	'tiers.contact.mobile': 'Mobile',
	'tiers.contact.fax': 'Télécopie',
	'tiers.contact.courriel': 'Courriel',
	'tiers.contact.site_web': 'Site web',
	'tiers.contact.autre': 'Autre',
	'tiers.statut.actif': 'Actif',
	'tiers.statut.archive': 'Archivé',
	'tiers.probleme.obligatoire': 'Ce champ est obligatoire.',
	'tiers.probleme.trop_long': 'Ce texte est trop long ({max} caractères au plus).',
	'tiers.probleme.forme_code':
		'Le code ne peut contenir que des majuscules sans accent, des chiffres, « . », « _ » et « - » (20 caractères au plus).',
	'tiers.probleme.forme_devise':
		'La devise s’écrit en trois lettres (par exemple le code ISO 4217).',
	'tiers.probleme.forme_pays': 'Le pays s’écrit en deux lettres (code ISO 3166-1).',
	'tiers.probleme.type_en_double': 'Ce type d’identifiant est déjà saisi : un seul par type.',
	'tiers.probleme.ligne_vide': 'Renseignez au moins un champ de cette ligne, ou supprimez-la.',
	'tiers.probleme.trop_de_lignes': 'Trop de lignes : {max} au plus.',
	'tiers.avertissement.identifiant_doublon':
		'Un autre tiers du dossier porte le même identifiant ({type}). Ce n’est pas bloquant : vérifiez qu’il ne s’agit pas d’un doublon.',
	'tiers.avertissement.courriel_forme':
		'Un courriel de la fiche n’a pas la forme d’une adresse électronique. Ce n’est pas bloquant.',
	'tiers.avertissement.compte_bancaire_doublon':
		'Un autre tiers du dossier porte le même numéro bancaire. Ce n’est pas bloquant : vérifiez qu’il ne s’agit pas d’un doublon.',
	'tiers.avertissement.noms_differents':
		'Les noms des deux tiers sont différents : vérifiez qu’il s’agit bien de la même personne.',
	'tiers.avertissement.identifiants_differents':
		'Les identifiants légaux des deux tiers diffèrent (type {type}) : vérifiez qu’il s’agit bien de la même personne.',
	'tiers.avertissement.inconnu':
		'Le serveur signale un avertissement que cette version de l’interface ne sait pas expliquer.',
	'tiers.erreur.interdit':
		'Action refusée par le serveur. Elle peut être réservée à un autre rôle, ou exiger une ré-authentification récente : réessayez après vous être ré-authentifié.',
	'tiers.erreur.introuvable':
		'Ce tiers est introuvable dans ce dossier. Retournez à la liste et rechargez-la.',
	'tiers.erreur.classement':
		'Le serveur a refusé la demande. Le type du tiers n’est peut-être pas admis sur ce compte collectif, ou le compte n’est plus utilisable : choisissez un autre type ou un autre compte.',
	'tiers.erreur.comptes':
		'Le serveur a refusé les coordonnées bancaires : une ligne est invalide ou cite une ligne inconnue. Rechargez la fiche et recommencez.',
	'tiers.erreur.rupture_sans_fusion':
		'Ce tiers n’est la source d’aucune fusion en cours : il n’y a rien à rompre.',
	'tiers.erreur.etape_deja_faite':
		'Cette étape est déjà faite pour ce tiers et ceux fusionnés dans lui : il n’y a rien à anonymiser.',
	'tiers.erreur.archivage_sans_changement':
		'Le tiers est déjà dans l’état demandé. Rechargez la fiche.',

	// Tiers : archivage, fusion, anonymisation (actions réservées à l'administrateur).
	'tiers.archivage.explication':
		'Un tiers archivé n’accepte plus de nouvelle ligne au brouillon ; ses écritures validées, ses lettrages et ses éditions restent consultables. Il n’est jamais supprimé, et peut être désarchivé.',
	'tiers.fusion.explication':
		'La fusion est un lien : les écritures déjà validées ne sont pas réécrites et gardent le tiers d’origine, qui fait partie de leur contenu protégé. Le tiers source est archivé ; les lettrages, l’échéancier et les éditions lisent désormais, pour ses lignes, le tiers cible. La fusion ne se supprime pas : elle se défait par une rupture, enregistrée à la suite. Les deux tiers n’ont pas à avoir le même type ni le même compte collectif (un même tiers saisi client et fournisseur se fusionne) : si leurs noms ou leurs identifiants légaux diffèrent, un avertissement non bloquant vous le dit avant la confirmation. Un tiers déjà engagé dans une fusion ne peut pas être fusionné à nouveau.',
	'tiers.fusion.rupture_explication':
		'Défait la fusion en cours dont ce tiers est la source : ses lignes redeviennent lues sous son propre nom. La rupture est enregistrée à la suite de la fusion, qui reste dans l’historique. Le serveur la refuse si un lettrage depuis la fusion associe des lignes de la source à celles de la cible.',
	'tiers.fusion.rupture_effets':
		'Effets : ce tiers est de nouveau lu sous son propre nom dans les lettrages, l’échéancier et les éditions. Il reste archivé : la rupture ne le désarchive pas (désarchivez-le ensuite si besoin). Aucune écriture n’est modifiée ; la rupture est enregistrée à la suite de la fusion, qui reste dans l’historique.',
	'tiers.fusion.rupture_faite':
		'Fusion rompue : ce tiers est de nouveau lu sous son propre nom. Il reste archivé : désarchivez-le dans la section « Archivage » si besoin.',
	'tiers.fiche.perimee':
		'La fiche a changé sur le serveur (par exemple après une anonymisation) alors que vous aviez des saisies non enregistrées. Elles sont conservées, mais l’enregistrement est suspendu : elles peuvent viser des lignes disparues. Recopiez ce que vous voulez garder, puis rechargez la fiche.',
	'tiers.fusion.reauth_annulee': 'Action annulée : la ré-authentification n’a pas eu lieu.',
	'tiers.fusion.incertaine':
		'Le serveur a répondu, mais sa réponse est illisible : la fusion a peut-être été faite. Rechargez la fiche avant de recommencer.',
	'tiers.anonymisation.explication':
		'L’anonymisation efface des données personnelles de la fiche, en deux étapes. Chacune est irréversible : aucune donnée effacée ne peut être récupérée. Le tiers, les tiers fusionnés dans lui, leur code, leur type et leur compte collectif sont conservés, et aucune écriture validée n’est touchée ; les libellés d’écriture et les pièces justificatives restent aussi.',
	'tiers.anonymisation.contact.effet':
		'Étape « contact » : efface les adresses, les moyens de contact, les coordonnées bancaires et le motif d’archivage. Le nom et les identifiants légaux restent, car ils figurent sur les pièces conservées.',
	'tiers.anonymisation.complete.effet':
		'Étape « complète » : efface en plus le nom et les identifiants légaux, et les motifs des fusions et ruptures qui citent le tiers. Elle comprend l’étape « contact ». Le serveur ne l’accepte qu’une fois la durée de conservation écoulée depuis la dernière écriture du tiers.',
	'tiers.anonymisation.conditions':
		'Le serveur vérifie seul les conditions (tiers archivé, solde nul, aucune échéance ouverte, aucun brouillon qui le cite, délai écoulé pour l’étape complète) et affiche son refus ; l’interface ne les devine pas.',
	'tiers.anonymisation.irreversible':
		'Je comprends que cette anonymisation est irréversible et que les données effacées ne pourront pas être récupérées.',
	'tiers.anonymisation.reauth_annulee':
		'Anonymisation annulée : la ré-authentification n’a pas eu lieu.',
	'tiers.anonymisation.incertaine':
		'Le serveur a répondu, mais sa réponse est illisible : l’anonymisation a peut-être été faite. Rechargez la fiche avant de recommencer.',

	// Motifs de refus des routes de tiers (409 et 422), traduits sans rien citer de la requête.
	'saisie.motif.tiers_identifiant_type_inconnu':
		'Un type d’identifiant n’est pas admis pour le pays du dossier, ou est saisi deux fois.',
	'saisie.motif.tiers_compte_bancaire_type_inconnu':
		'Le type d’une coordonnée bancaire n’est pas admis.',
	'saisie.motif.tiers_valeur_invalide':
		'Une valeur de la fiche est vide, trop longue ou mal formée (code, devise, pays).',
	'saisie.motif.tiers_caractere_invalide':
		'Une valeur de la fiche contient un caractère de contrôle ou de format invisible, refusé.',
	'saisie.motif.tiers_trop_d_identifiants': 'Trop d’identifiants légaux sur cette fiche.',
	'saisie.motif.tiers_trop_d_adresses': 'Trop d’adresses sur cette fiche.',
	'saisie.motif.tiers_trop_de_contacts': 'Trop de moyens de contact sur cette fiche.',
	'saisie.motif.tiers_trop_de_comptes_bancaires': 'Trop de coordonnées bancaires sur cette fiche.',
	'saisie.motif.tiers_code_deja_utilise':
		'Ce code est déjà utilisé par un autre tiers du dossier : choisissez-en un autre.',
	'saisie.motif.tiers_code_tirage_impossible':
		'Aucun code n’a pu être attribué automatiquement : saisissez un code.',
	'saisie.motif.fusion_chainee':
		'Fusion refusée : l’un des deux tiers est déjà engagé dans une fusion en cours (une cible ne peut pas être source, ni l’inverse).',
	'saisie.motif.fusion_non_rompable':
		'Rupture refusée : un lettrage fait depuis la fusion associe des lignes de la source à celles de la cible.',
	'saisie.motif.tiers_non_archive':
		'Anonymisation refusée : le tiers, ou un tiers fusionné dans lui, n’est pas archivé.',
	'saisie.motif.tiers_solde_non_nul':
		'Anonymisation refusée : le solde du tiers, ou d’un tiers fusionné dans lui, n’est pas nul.',
	'saisie.motif.tiers_echeance_ouverte':
		'Anonymisation refusée : une échéance saisie du tiers reste ouverte.',
	'saisie.motif.tiers_brouillon_en_cours':
		'Anonymisation refusée : un brouillon cite encore ce tiers (ou un tiers fusionné dans lui). Validez-le ou supprimez-le d’abord.',
	'saisie.motif.anonymisation_delai_non_ecoule':
		'Anonymisation complète refusée : la durée de conservation depuis la dernière écriture du tiers n’est pas écoulée.',

	// Éditions de tiers (balance âgée, grand livre et balance auxiliaires, relevé de compte).
	'edition_tiers.nature.balance-agee': 'Balance âgée',
	'edition_tiers.nature.grand-livre': 'Grand livre auxiliaire',
	'edition_tiers.nature.balance': 'Balance auxiliaire',
	'edition_tiers.nature.releve': 'Relevé de compte d’un tiers',
	'edition_tiers.contenu.activite': 'Activité de la période',
	'edition_tiers.contenu.ouvertes': 'Lignes ouvertes à une date',
	'edition_tiers.tranche.non_echu': 'Non échu',
	'edition_tiers.tranche.bornee': '{de} à {a} jours',
	'edition_tiers.tranche.au_dela': 'Plus de {borne} jours',
	'edition_tiers.statut.ouverte': 'Ouverte',
	'edition_tiers.statut.partiellement_reglee': 'Partiellement réglée',
	'edition_tiers.statut.soldee': 'Soldée',
	'edition_tiers.lettre_posterieure': '{lettre} (lettrage postérieur à la date)',
	'edition_tiers.legende_posterieure':
		'* Lettrage dont une ligne est postérieure à la date de l’édition : il ne solde pas la ligne à cette date.',
	'edition_tiers.brouillon': 'Brouillon (provisoire)',
	'edition_tiers.liste_tronquee':
		'Liste de tiers tronquée : le dossier compte plus de tiers que l’écran n’en charge. Les tiers absents de la liste sont cités par le début de leur identifiant et ne peuvent pas être choisis ici.',
	'edition_tiers.tiers_inconnu': 'Tiers {ref}',
	'edition_tiers.avertissement.lettrage_hors_perimetre':
		'{nombre} lien(s) de lettrage rattachent une ligne de cette édition à une ligne antérieure au périmètre lu (à-nouveaux) : les tranches peuvent différer du solde du compte auxiliaire.',
	'edition_tiers.avertissement.inconnu': 'Avertissement du serveur « {code} » ({nombre}).',
	'edition_tiers.lignes_sans_tiers':
		'{nombre} ligne(s) sans tiers de comptes collectifs sont écartées de cette édition : elles ne figurent qu’aux éditions générales.',
	'edition_tiers.incomplete':
		'Édition incomplète : seules les pages chargées sont affichées. Les totaux généraux portent sur toute l’édition.',
	'edition_tiers.bornes_refusees':
		'Le serveur a refusé les bornes des tranches. Corrigez-les, ou videz le champ pour utiliser les bornes par défaut du serveur.',
	'filtre_tiers.date': 'La date de l’édition n’est pas une date valide.',
	'filtre_tiers.bornes':
		'Les bornes sont des nombres entiers de jours, séparés par des virgules (par exemple 30, 60, 90).',
	'filtre_tiers.trop_de_bornes': 'Au plus {max} valeurs dans la liste des bornes.',
	'filtre_tiers.tiers': 'Un tiers du filtre est illisible.',
	'filtre_tiers.trop_de_tiers': 'Au plus {max} tiers dans le filtre.',
	'filtre_tiers.tiers_releve': 'Choisissez le tiers du relevé.',
	'csv.code_tiers': 'Code du tiers',
	'csv.echeance': 'Échéance',
	'csv.residuel': 'Résiduel',
	'csv.statut': 'Statut',
	'csv.lettres': 'Lettres',
	'csv.retard': 'Retard (jours)',
	'csv.date_edition': 'Date de l’édition',
	'csv.perimetre_depuis': 'Lignes lues depuis le',
	'csv.lignes_sans_tiers': 'Lignes sans tiers écartées',
	'csv.soldes_debiteurs': 'Soldes débiteurs',
	'csv.soldes_crediteurs': 'Soldes créditeurs',
	'csv.bornes': 'Bornes des tranches (jours)',
	'csv.contenu': 'Contenu',

	// Trésorerie et relevés (L3-29) : types, avertissements du serveur, statuts de lignes.
	'tresorerie.type.banque': 'Banque',
	'tresorerie.type.caisse': 'Caisse',
	'tresorerie.type.portefeuille': 'Portefeuille (mobile money)',
	'tresorerie.avertissement.caisse_solde_crediteur':
		'La caisse a un solde créditeur de {solde} : une caisse ne peut pas être créditrice (présomption d’irrégularité). Rien n’est bloqué.',
	'tresorerie.avertissement.portefeuille_solde_crediteur':
		'Le portefeuille a un solde créditeur de {solde} : il doit être débiteur ou nul. Rien n’est bloqué.',
	'tresorerie.avertissement.caisse_plafond_depasse':
		'Le solde de la caisse ({solde}) dépasse le plafond fixé par le dossier ({plafond}). Rien n’est bloqué.',
	'tresorerie.avertissement.virement_interne_non_solde':
		'Le compte de virements internes {compte} n’est pas soldé ({solde}) : il doit revenir à zéro, par le lettrage.',
	'tresorerie.avertissement.compte_ecart_non_designe':
		'Arrêté enregistré, mais aucun compte d’écart n’est désigné pour cette caisse : aucun brouillon d’écart n’a été proposé.',
	'tresorerie.avertissement.brouillon_ecart_non_cree':
		'Arrêté enregistré, mais le brouillon d’écart n’a pas pu être créé : {raison}',
	'tresorerie.avertissement.raison_inconnue': 'motif non reconnu par cette version de l’interface.',
	'tresorerie.avertissement.inconnu':
		'Le serveur signale un avertissement que cette version de l’interface ne sait pas expliquer.',
	'releve.statut.a_proposer': 'À proposer',
	'releve.statut.proposee': 'Brouillon proposé',
	'releve.statut.comptabilisee': 'Comptabilisée',
	'releve.statut.a_justifier': 'À justifier (compte d’attente)',
	'releve.avertissement.lignes_deja_importees':
		'{nombre} ligne(s) déjà importée(s) ont été ignorées (doublons) : rien n’est compté deux fois.',
	'releve.avertissement.releve_rupture_solde':
		'Le solde de début ne reprend pas le solde de fin du relevé précédent du compte : vérifiez qu’il ne manque pas un relevé.',
	'releve.avertissement.releve_soldes_ambigus':
		'Le sens du fichier n’a pas pu être déterminé : les soldes lus ne sont pas retenus (déclarez les soldes pour lever l’ambiguïté).',
	'releve.avertissement.inconnu':
		'Le serveur signale un avertissement que cette version de l’interface ne sait pas expliquer.',
	'releve.alerte.libelle_formule':
		'Le texte commence comme une formule de tableur : il est conservé tel quel et n’est jamais exécuté.',
	'releve.alerte.caractere_bidirectionnel':
		'Le texte contient un caractère de direction d’écriture, qui peut masquer son contenu.',
	'releve.alerte.inconnue': 'Alerte du serveur non reconnue par cette version de l’interface.',
	'releve.sur_total': '{n} sur {total}',
	'releve.ignoree.inconnu': 'motif non reconnu par cette version de l’interface.',
	'releve.probant.importe_non_certifie': 'relevé importé, non certifié',
	'tresorerie.arrete.rechargement':
		'Arrêté enregistré, mais la liste des arrêtés n’a pas pu être rechargée : actualisez la page.',
	'releve.suite_tronquee':
		'La liste est limitée à la première page : chargez la suite pour voir tout le reste.',
	'releve.ignoree.montant_nul': 'montant nul (une ligne d’écriture à zéro est refusée).',
	'releve.ignoree.devise_differente': 'devise lue différente de celle du compte.',
	'releve.ignoree.deja_proposee': 'une proposition de brouillon existe déjà pour cette ligne.',
	'releve.ignoree.non_reconnue': 'paiement non reconnu par une règle de prélèvement.',
	'releve.ignoree.code_hors_regle': 'code de prélèvement absent du paramétrage de la règle.',
	'releve.ignoree.dates_differentes': 'lignes de dates différentes : un brouillon n’a qu’une date.',
	'releve.ignoree.compte_frais_non_designe':
		'frais rattachés, mais aucun compte de frais n’est paramétré.',
	'releve.ignoree.montant_net_nul': 'net nul (somme des lignes de l’opération).',
	'releve.regle.aide':
		'Une règle propose un brouillon, jamais une écriture : la contrepartie porte le montant entier de la ligne. Aucune formule n’est évaluée. Une règle versionnée ne se modifie pas : une nouvelle version la remplace (désactiver publie une version inactive).',

	// Prélèvements (L3-29, PR 18c) : un mécanisme, aucune thèse comptable ; le serveur contrôle, ne recalcule rien.
	'prelevement.role.charge_prelevement': 'Charge de prélèvement (le dossier le supporte)',
	'prelevement.role.dette_collectee': 'Dette collectée (le dossier collecte et reverse)',
	'prelevement.nature.paiement': 'Paiement',
	'prelevement.nature.prelevement': 'Prélèvement',
	'prelevement.nature.frais': 'Frais',
	'prelevement.statut.calcule': 'Calculé',
	'prelevement.statut.conforme': 'Conforme au contrôle',
	'prelevement.statut.ecart': 'Écart avec le contrôle',
	'prelevement.statut.exonere': 'Exonéré',
	'prelevement.statut.non_calculable': 'Non calculable',
	'prelevement.motif.sans_version':
		'aucune version des paramètres fiscaux du pays ne couvre cette date.',
	'prelevement.motif.absent_de_la_version':
		'ce code est absent de la version des paramètres applicable à cette date.',
	'prelevement.motif.hors_validite': 'ce code n’est pas valide à cette date.',
	'prelevement.motif.devise_differente': 'devise de la version différente de celle de tenue.',
	'prelevement.motif.assiette_non_trouvee': 'assiette non trouvée sur la ligne.',
	'prelevement.motif.assiette_hors_bornes': 'assiette hors des bornes de la version.',
	'prelevement.motif.inconnue': 'exonération inconnue de la version applicable.',
	'prelevement.motif.seuil_depasse': 'seuil d’exonération dépassé.',
	'prelevement.motif.autre': 'motif non reconnu par cette version de l’interface.',
	'prelevement.fenetre':
		'La fenêtre de temps du seuil (cumul de plusieurs opérations) n’est pas contrôlée.',
	'prelevement.controle.aide':
		'Le montant du relevé n’est jamais recalculé : le calcul sert de contrôle, un écart est signalé et n’empêche rien.',
	'fv.lot.sans.vide': 'Aucune proposition n’est sélectionnée.',
	'fv.lot.sans.trop_grand':
		'Le lot dépasse le plafond de l’instance : désélectionnez des propositions.',
	'fv.lot.sans.montant_illisible':
		'Le montant total du lot n’a pas pu être calculé : le lot ne peut pas être validé.',
	'fv.lot.sans.identifiant_illisible':
		'Une proposition du lot a un identifiant illisible : rechargez la file.',
	'fv.lot.change':
		'La file ou la sélection a changé pendant la confirmation : la confirmation est fermée et rien n’a été validé. Relisez le lot, puis rouvrez la confirmation.',
	'mj.etat.aucune': 'Aucune demande',
	'mj.etat.ouverte': 'Demande ouverte',
	'mj.etat.repondue': 'Répondue',
	'mj.etat.traitee': 'Traitée',
	'mj.etat.annulee': 'Demande annulée',
	'mj.hors_periode': 'Hors de toute période',
	'mj.periode': '{debut} au {fin} (exercice {exercice})',
	'fv.code_inconnu': 'Code « {code} » (non reconnu par cette version de l’interface)',
	'fv.niveau.faible': 'Faible',
	'fv.niveau.moyen': 'Moyen',
	'fv.niveau.eleve': 'Élevé',
	'fv.niveau.aucun': 'Non évalué',
	'fv.raison.controle_bloquant': 'Un contrôle bloquant a échoué.',
	'fv.raison.controles_non_executes': 'Les contrôles n’ont pas tous pu être exécutés.',
	'fv.raison.compte_hors_plan': 'Un compte proposé n’est pas dans le plan du dossier.',
	'fv.raison.compte_a_creer_signale': 'Un compte est à créer.',
	'fv.raison.classification_illisible': 'Le document est illisible.',
	'fv.raison.classification_incomplete': 'Le document est incomplet.',
	'fv.raison.champ_illisible': 'Un champ du document est illisible.',
	'fv.raison.qualite_image_basse': 'La qualité de l’image est basse.',
	'fv.raison.imputation_non_confirmee':
		'L’imputation n’est confirmée ni par une règle ni par l’historique.',
	'fv.raison.tiers_inconnu': 'Le tiers n’est pas connu du dossier.',
	'fv.raison.alerte_controle': 'Un contrôle d’anomalie a levé une alerte.',
	'fv.raison.alerte_modele': 'Le modèle a signalé une alerte.',
	'fv.raison.qualite_image_intermediaire': 'La qualité de l’image est intermédiaire.',
	'fv.raison.montant_comparables_insuffisants':
		'Pas assez d’écritures comparables pour juger le montant.',
	'fv.raison.montant_anormal': 'Le montant s’écarte de l’historique du tiers.',
	'fv.raison.montant_non_verifiable': 'Le montant n’a pas pu être vérifié.',
	'fv.raison.coordonnees_differentes': 'Les coordonnées bancaires diffèrent de celles du tiers.',
	'fv.raison.coordonnees_inconnues':
		'Les coordonnées bancaires du document sont inconnues du tiers.',
	'fv.raison.devise_etrangere': 'Le document est dans une autre devise que celle du dossier.',
	'fv.raison.ecart_de_change': 'Un écart de change est à constater.',
	'fv.raison.immobilisation_probable': 'Le bien est probablement une immobilisation.',
	'fv.raison.avoir_deduit_du_total': 'Un avoir est déduit du total.',
	'fv.raison.regle_validee': 'Une règle d’imputation validée s’applique.',
	'fv.raison.imputation_identique_historique':
		'Imputation identique aux dernières écritures du tiers.',
	'fv.alerte.immobilisation_probable': 'Immobilisation probable.',
	'fv.alerte.cca_probable': 'Charge constatée d’avance probable.',
	'fv.alerte.tva_non_recuperable_possible': 'TVA peut-être non récupérable.',
	'fv.alerte.tiers_nouveau': 'Le tiers est nouveau.',
	'fv.alerte.compte_a_creer': 'Aucun compte candidat ne convient : un compte est à créer.',
	'fv.alerte.devise': 'Devise différente de celle du dossier.',
	'fv.alerte.retenue_a_la_source': 'Retenue à la source mentionnée.',
	'fv.origine.regle': 'règle d’imputation',
	'fv.origine.historique': 'historique du tiers',
	'fv.origine.modele': 'proposition du modèle',
	'fv.etat_piece.proposee': 'Proposée',
	'fv.motif.niveau_non_eleve': 'Le niveau n’est pas « élevé ».',
	'fv.motif.alertes_presentes': 'Des alertes sont présentes.',
	'fv.motif.a_revoir': 'Le brouillon est marqué « à revoir ».',
	'fv.motif.retouche_humaine': 'Un humain a retouché le brouillon.',
	'fv.motif.proposition_absente': 'La proposition de l’IA est absente.',
	'fv.motif.niveau_incoherent': 'Le niveau inscrit ne correspond plus à ses raisons.',
	'fv.motif.tiers_inutilisable': 'Le tiers n’est plus utilisable.',
	'fv.motif.piece_absente': 'La pièce est absente.',
	'fv.motif.piece_ecartee': 'La pièce a été écartée.',
	'fv.motif.piece_non_proposee': 'La pièce n’est plus à l’état « proposée ».',
	'fv.motif.doublon_en_attente': 'Un doublon proposé attend une décision.',
	'fv.motif.piece_absorbee': 'La pièce a été absorbée par une fusion.',
	'fv.doublon.motif.logique_probable': 'Mêmes éléments logiques (tiers, date, montant).',
	'fv.doublon.motif.recu_facture_achat': 'Reçu et facture d’achat du même achat.',
	'fv.doublon.motif.logique_possible':
		'Éléments logiques proches (tiers, date, montant) : doublon possible.',
	'fv.doublon.motif.avis_reference': 'Avis de virement : même référence que le mouvement.',
	'fv.doublon.motif.avis_montant_date':
		'Avis de virement : même montant, même sens et date proche.',
	'fv.doublon.proposition.fusion': 'Fusion proposée',
	'fv.doublon.proposition.lien': 'Lien proposé',
	'fv.doublon.decision.fusion': 'Fusion confirmée',
	'fv.doublon.decision.lien': 'Lien confirmé',
	'fv.doublon.decision.distinct': 'Documents distincts'
} as const;

/** Clé d'un message du catalogue. */
export type Cle = keyof typeof fr;
