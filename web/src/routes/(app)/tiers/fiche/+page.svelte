<script lang="ts">
	import { resolve } from '$app/paths';
	import type { Resultat } from '#lib/api/resultat.ts';
	import { requeteLienReleveTiers } from '#lib/api/editions-tiers.ts';
	import { tenter } from '#lib/api/resultat.ts';
	import {
		lireComptesBancaires,
		lireFicheTiers,
		type ComptesBancairesTiers,
		type FicheTiers
	} from '#lib/api/tiers.ts';
	import { api } from '#lib/application.ts';
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import AnonymisationTiers from '#lib/composants/tiers/AnonymisationTiers.svelte';
	import ArchivageTiers from '#lib/composants/tiers/ArchivageTiers.svelte';
	import AvertissementsTiers from '#lib/composants/tiers/AvertissementsTiers.svelte';
	import ComptesBancaires from '#lib/composants/tiers/ComptesBancaires.svelte';
	import FormulaireFiche from '#lib/composants/tiers/FormulaireFiche.svelte';
	import FusionTiers from '#lib/composants/tiers/FusionTiers.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import {
		ROLES_TIERS_ADMINISTRATION,
		ROLES_TIERS_CREATION,
		ROLES_TIERS_FICHE
	} from '#lib/contexte-dossier.ts';
	import {
		bancairesChanges,
		libelleStatutTiers,
		libelleTypeTiers,
		typesIdentifiantsBancaires,
		typesIdentifiantsLegaux
	} from '#lib/tiers.ts';
	import '#lib/styles/editions.css';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	// La fiche et les coordonnées suivent les données de la page, puis les réponses des actions.
	let fiche = $derived<FicheTiers | null>(
		data.contenu?.ok ? data.contenu.valeur.valeur.fiche : null
	);
	let bancaires = $derived<Resultat<ComptesBancairesTiers> | null>(
		data.contenu?.ok ? data.contenu.valeur.valeur.bancaires : null
	);
	/**
	 * Change quand les coordonnées relues diffèrent de celles affichées (l'anonymisation les efface) :
	 * la section est alors recréée, jamais enregistrée avec des identifiants disparus. Le formulaire
	 * de la fiche, lui, décide seul s'il peut être recréé sans perdre de saisies.
	 */
	let revisionBancaires = $state(0);

	function appliquer(nouvelle: FicheTiers): void {
		fiche = nouvelle;
	}

	/** Relit la fiche et les coordonnées après une action sensible (efface des données). */
	async function relire(): Promise<void> {
		if (!data.contenu?.ok || fiche === null) return;
		const { cabinet, dossier, membre } = data.contenu.valeur.contexte;
		const id = fiche.id;
		const [nouvelle, comptes] = await Promise.all([
			lireFicheTiers(api, cabinet, dossier, id),
			ROLES_TIERS_FICHE.includes(membre.role)
				? tenter(() => lireComptesBancaires(api, cabinet, dossier, id))
				: null
		]);
		fiche = nouvelle;
		if (bancairesChanges(bancaires, comptes)) revisionBancaires += 1;
		bancaires = comptes;
	}
</script>

<svelte:head>
	<title>Fiche de tiers — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>Tiers</h1>
	<MessageErreur erreur={data.contenu.erreur} contexte="La fiche n’a pas pu être chargée." />
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	{@const role = contexte.membre.role}
	{@const pack = valeur.pack?.ok ? valeur.pack.valeur : null}
	{@const typesLegaux = typesIdentifiantsLegaux(pack, contexte.regional.pays)}
	{@const nomPays =
		pack?.pays.find((p) => p.code === contexte.regional.pays)?.nom ?? contexte.regional.pays}
	<h1>
		{#if fiche}
			Tiers — <bdi>{fiche.nom}</bdi>
			{#if !fiche.actif}<span class="badge">{libelleStatutTiers(false)}</span>{/if}
			{#if fiche.fusion !== null}<span class="badge">Fusionné</span>{/if}
			{#if fiche.anonymisation.includes('complete')}<span class="badge">Anonymisé</span>
			{:else if fiche.anonymisation.includes('contact')}<span class="badge">
					Données de contact effacées
				</span>{/if}
		{:else}
			Nouveau tiers — {contexte.nomDossier.nom}
		{/if}
	</h1>
	<NavigationDossier cabinet={contexte.cabinet} dossier={contexte.dossier} actif="tiers" {role} />
	<p>
		<a href={resolve(`tiers/?cabinet=${contexte.cabinet}&dossier=${contexte.dossier}`)}>
			← Retour à la liste des tiers
		</a>
	</p>

	{#if fiche === null && !ROLES_TIERS_CREATION.includes(role)}
		<div class="message message-avertissement" role="alert">
			<p>Votre rôle ne permet pas de créer un tiers.</p>
		</div>
	{:else}
		{#if fiche}
			<p class="aide">
				Code <span class="mono">{fiche.code}</span> · {libelleTypeTiers(fiche.type)} · compte collectif
				<span class="mono">{fiche.compte_collectif}</span> · {libelleStatutTiers(fiche.actif)}
			</p>
			<!-- Relevé de compte depuis la fiche du tiers : Tryton `account/account.xml:722-726` (grand
				livre par tiers relié à la fiche, `form_relate` sur `party.party`) ; OCA
				`partner_statement/views/activity_statement.xml:172-177` (relevé d'activité, rapport sur
				`res.partner`). Odoo cœur n'a que le bouton des factures (`account/views/partner_view.xml:136`) :
				non repris. Tiers fusionné (ADR 0031, point 4 : les éditions lisent le tiers cible) : le lien
				mène au relevé du tiers CIBLE, dont les lignes de la source font partie ; choix Sigma. Le
				serveur décide de l'accès et du contenu. -->
			{@const cibleReleve = fiche.fusion?.cible ?? fiche.id}
			{@const requeteReleve = requeteLienReleveTiers(
				contexte.cabinet,
				contexte.dossier,
				cibleReleve
			)}
			{#if requeteReleve !== null}
				<p>
					<a href={resolve(`editions-tiers/?${requeteReleve}`)}>
						{fiche.fusion !== null
							? 'Relevé de compte du tiers cible (qui reprend les lignes de ce tiers)'
							: 'Relevé de compte de ce tiers'}
					</a>
				</p>
			{/if}
			{#if fiche.fusion !== null}
				<!-- Tryton `party/view/party_form.xml:15-16` : le tiers remplaçant est montré sur la fiche. -->
				<div class="message message-avertissement" role="status">
					<p>
						Ce tiers est fusionné dans un autre tiers : ses lignes sont lues comme celles du tiers
						cible.
						<a
							href={resolve(
								`tiers/fiche/?cabinet=${contexte.cabinet}&dossier=${contexte.dossier}&tiers=${fiche.fusion.cible}`
							)}
						>
							Ouvrir la fiche du tiers cible
						</a>
					</p>
				</div>
			{/if}
			{#if fiche.sources_fusion.length > 0}
				<p class="aide">
					{fiche.sources_fusion.length}
					{fiche.sources_fusion.length > 1 ? 'tiers sont fusionnés' : 'tiers est fusionné'} dans ce tiers.
				</p>
			{/if}
			<AvertissementsTiers
				avertissements={fiche.avertissements}
				typesIdentifiants={typesLegaux}
				cabinet={contexte.cabinet}
				dossier={contexte.dossier}
			/>
		{/if}

		{#if valeur.comptes.ok === false}
			<MessageErreur
				erreur={valeur.comptes.erreur}
				contexte="Le plan de comptes n’a pas pu être chargé."
			/>
		{/if}

		{#key fiche?.id ?? 'nouveau'}
			<FormulaireFiche
				cabinet={contexte.cabinet}
				dossier={contexte.dossier}
				{fiche}
				comptes={valeur.comptes.ok ? valeur.comptes.valeur : null}
				typesIdentifiants={typesLegaux}
				{nomPays}
				devises={pack?.devises.map((d) => d.code) ?? []}
				peutModifier={fiche === null
					? ROLES_TIERS_CREATION.includes(role)
					: ROLES_TIERS_FICHE.includes(role)}
				onenregistre={appliquer}
			/>
		{/key}

		{#if fiche}
			{#key `${fiche.id}:${revisionBancaires}`}
				<ComptesBancaires
					cabinet={contexte.cabinet}
					dossier={contexte.dossier}
					tiers={fiche.id}
					initial={bancaires}
					typesBancaires={typesIdentifiantsBancaires(pack)}
					peutModifier={ROLES_TIERS_FICHE.includes(role)}
				/>
			{/key}
			<ArchivageTiers
				cabinet={contexte.cabinet}
				dossier={contexte.dossier}
				{fiche}
				regional={contexte.regional}
				peutModifier={ROLES_TIERS_FICHE.includes(role)}
				onmaj={appliquer}
			/>
			{#if ROLES_TIERS_ADMINISTRATION.includes(role)}
				<h2>Actions réservées à l’administrateur</h2>
				<p class="aide">
					Ces actions exigent une session récemment authentifiée : une ré-authentification vous est
					demandée si besoin. Le serveur décide et affiche son refus.
				</p>
				{#key fiche.id}
					<FusionTiers
						cabinet={contexte.cabinet}
						dossier={contexte.dossier}
						{fiche}
						typesIdentifiants={typesLegaux}
						onrelire={relire}
					/>
					<AnonymisationTiers
						cabinet={contexte.cabinet}
						dossier={contexte.dossier}
						{fiche}
						onrelire={relire}
					/>
				{/key}
			{/if}
		{/if}
	{/if}
{/if}
